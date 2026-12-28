//! Demonstrates a bespoke Priority Time Petri Net (`PtpnSchema`) modeled
//! directly over `Net<PtpnSchema>` using `define_net_schema!`, without touching
//! `UniversalModel` until external codec export via `UniversalModel::lift_from`.
//!
//! Run with: `cargo run --example custom_ptpn_schema`

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use unipn::analysis::invariants::{FarkasLimits, p_semiflows};
use unipn::analysis::tpn::{TpnSemantics, state_class_graph};
use unipn::{
    AnalysisConfig, BoundedCapacity, BuiltinExplorer, CapacityClampEvent, CapacityPolicy,
    ClockPolicy, ExternalCodec, IndependenceAmpleSelector, Interval, NetBuilder, NetLike,
    ObservableTransitionSystem, PorExplorer, PorPreservation, PriorityIndependence, RomeoCodec,
    StateExplorer, StructuralArcIndependence, TimingSpec, UnionIndependence,
    UniversalModel, define_net_schema,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct PtpnPlaceMeta {
    saturate: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct PtpnTransMeta {
    core: i32,
    suspendable: bool,
}

define_net_schema! {
    /// Compact schema tailored for priority-timed real-time scheduling nets.
    struct PtpnSchema {
        Capacity = BoundedCapacity,
        Priority = i32,
        Timing = Interval<u64>,
        PlaceExt = PtpnPlaceMeta,
        TransitionExt = PtpnTransMeta,
    }
}

fn main() {
    let mut b: NetBuilder<PtpnSchema> = NetBuilder::new();

    let p_ready = b.add_marked_place_with(
        "ready",
        (),
        BoundedCapacity::unbounded(),
        PtpnPlaceMeta { saturate: false },
        1,
    );
    let p_buf = b.add_marked_place_with(
        "buf",
        (),
        BoundedCapacity::clamp(1),
        PtpnPlaceMeta { saturate: true },
        0,
    );
    let p_done = b.add_marked_place_with(
        "done",
        (),
        BoundedCapacity::unbounded(),
        PtpnPlaceMeta { saturate: false },
        0,
    );

    let t_hi = b.add_transition_with(
        "high_task",
        (),
        10,
        Interval::closed(1, 2),
        (),
        (),
        PtpnTransMeta {
            core: 0,
            suspendable: true,
        },
    );
    let t_lo = b.add_transition_with(
        "low_task",
        (),
        1,
        Interval::closed(3, 5),
        (),
        (),
        PtpnTransMeta {
            core: 1,
            suspendable: false,
        },
    );
    let t_overflow = b.add_transition_with(
        "overflow_task",
        (),
        5,
        Interval::closed(0, 1),
        (),
        (),
        PtpnTransMeta {
            core: 0,
            suspendable: false,
        },
    );

    b.add_input(p_ready, t_hi, 1);
    b.add_output(t_hi, p_buf, 2); // exceeds cap=1 and clamps cleanly
    b.add_input(p_ready, t_lo, 1);
    b.add_output(t_lo, p_done, 1);
    b.add_input(p_buf, t_overflow, 1);
    b.add_output(t_overflow, p_done, 1);

    let (net, state) = b.build();

    // 1. Static priority preemption via PriorityView (works on ANY Net<S>).
    let prio_enabled = net.with_priority().enabled(&state.marking);
    assert_eq!(prio_enabled, vec![t_hi]);

    // 2. StepObserver captures CapacityClampEvent when t_hi writes 2 tokens into cap=1 buf.
    let mut clamps: Vec<CapacityClampEvent> = Vec::new();
    let after_hi = net.fire_observed(&state.marking, &t_hi, &mut clamps).unwrap();
    assert_eq!(after_hi.tokens(p_buf), 1);
    assert_eq!(clamps.len(), 1);
    assert_eq!(clamps[0].capacity, 1);

    // 3. Dense-time DBM state-class graph runs directly on Net<PtpnSchema>.
    let scg = state_class_graph(
        &net,
        state.marking.clone(),
        TpnSemantics::default(),
        &AnalysisConfig::default(),
    )
    .expect("state-class graph");
    assert!(scg.states.iter().any(|sc| sc.marking.tokens(p_done) == 1));
    assert!(!scg.states.iter().any(|sc| sc.marking.tokens(p_buf) > 1));

    // 4. POR with UnionIndependence(StructuralArc, Priority) runs on Net<PtpnSchema>.
    let ind = UnionIndependence(
        StructuralArcIndependence::from_net(&net, HashSet::new()),
        PriorityIndependence::from_net(&net),
    );
    let por = PorExplorer::new(
        AnalysisConfig::default(),
        PorPreservation::Safety,
        IndependenceAmpleSelector::new(ind),
    )
    .explore(&net, state.marking.clone())
    .unwrap();
    let full = BuiltinExplorer::new(AnalysisConfig::default())
        .explore(&net, state.marking.clone())
        .unwrap();
    assert!(por.state_count() <= full.state_count());

    // 5. Structural Farkas P-semiflows work directly on Net<PtpnSchema>.
    //    With t_hi producing 2 into buf while t_overflow consumes 1, the incidence
    //    equations force y_ready = 2*y_buf = y_done = y_buf => y = 0.
    let flows = p_semiflows(&net, FarkasLimits::default()).expect("p-semiflows");
    assert!(flows.is_empty());

    // 6. Lift into UniversalModel only at the interoperability boundary (Romeo XML).
    let lifted = UniversalModel::lift_from(
        &net,
        &state.marking,
        |_| String::new(),
        |_| String::new(),
        |cap| BoundedCapacity::new(cap.limit, cap.policy),
        |&prio| prio,
        |&iv| {
            Some(
                TimingSpec::interval(iv)
                    .with_policy(ClockPolicy::EnablingMemory),
            )
        },
    );
    let (romeo_xml, _, deg) = RomeoCodec.export(&lifted).expect("Romeo export");
    assert!(romeo_xml.contains("<TPN>"));
    assert_eq!(lifted.net.places[p_buf.index()].capacity.policy, CapacityPolicy::Clamp);
    println!(
        "custom_ptpn_schema OK: scg_states={}, flows={}, romeo_bytes={}, deg_exact={}",
        scg.state_count(),
        flows.len(),
        romeo_xml.len(),
        deg.is_exact()
    );
}
