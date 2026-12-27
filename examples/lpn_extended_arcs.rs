//! Labeled Petri Net (LPN) composing extended arcs and static priorities.
//!
//! Profile: `Pt | ExtendedArcs | Labeled | Priority`.
//! Demonstrates:
//! - `Read`, `Inhibitor`, `Reset`, and `Broadcast` arcs in one model
//! - Place roles (`PlaceRoleTag`, `ControlSub`) and `CapacityPolicy::{Reject, Clamp}`
//! - Static preemption priority enforcement via `explore_lpn` (`PriorityView`)
//! - CTL, LTL, and stuttering refinement checking on the explored graph
//! - Explicit degradation tracking via `forget_priorities()` and `PnmlCodec`
//!
//! Run with: `cargo run --example lpn_extended_arcs`.

use unipn::{
    AnalysisConfig, ApproximationKind, CapacityPolicy, ControlSub, CtlFormula, ExternalCodec,
    LtlFormula, PlaceRoleTag, PnmlCodec, ProfileFlag, UniversalBuilder, UniversalPlace, check_ctl,
    check_ltl, check_net_refinement,
};

fn main() {
    let mut b = UniversalBuilder::new();

    let queue = b.add_marked_place(
        "queue",
        UniversalPlace::labeled("Queue")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_capacity(Some(2), CapacityPolicy::Reject),
        2,
    );
    let gate = b.add_labeled_place("gate", "Gate", 1);
    let busy = b.add_labeled_place("busy", "Busy", 0);
    let archive = b.add_marked_place(
        "archive",
        UniversalPlace::labeled("Archive")
            .with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd))
            .with_capacity(Some(2), CapacityPolicy::Clamp),
        0,
    );

    // High-priority preemptive drain: enabled only when `gate` has >= 1 (Read)
    // and `busy` is empty (Inhibitor). Moves all tokens from `queue` to `archive`
    // intact via Broadcast.
    let urgent_drain = b.add_priority_transition("urgent_drain", "drain", 10);
    b.add_read(gate, urgent_drain, 1);
    b.add_inhibitor(busy, urgent_drain, 1);
    b.add_read(queue, urgent_drain, 1);
    b.add_broadcast(queue, urgent_drain, archive);

    // Lower-priority worker step: only runs when `urgent_drain` is not enabled.
    let work = b.add_priority_transition("work", "work", 1);
    b.add_input(queue, work, 1);
    b.add_output(work, busy, 1);

    // Cleanup resets `busy` to empty unconditionally once `archive` has a token.
    let reset_busy = b.add_priority_transition("reset_busy", "reset", 0);
    b.add_read(archive, reset_busy, 1);
    b.add_reset(busy, reset_busy);

    let model = b.build_model();
    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));
    assert!(model.profiles.contains(ProfileFlag::Priority));
    assert!(model.profiles.is_lpn_subset());

    let graph = model.explore_lpn(&AnalysisConfig::default());
    // Priority 10 forces `urgent_drain` first, moving all 2 queued tokens into `archive`.
    assert!(
        graph
            .fired_transitions()
            .contains(&urgent_drain)
    );
    assert!(!graph.fired_transitions().contains(&work));

    let ctl = check_ctl(
        &graph,
        &CtlFormula::Ef {
            arg: Box::new(CtlFormula::Atom { atom: "archived" }),
        },
        |m, _| m.tokens(archive) == 2 && m.tokens(queue) == 0,
        |s| (*s).to_string(),
    );
    assert!(ctl.satisfied);

    let ltl = check_ltl(
        &graph,
        &LtlFormula::Always {
            arg: Box::new(LtlFormula::Atom { atom: "idle_busy" }),
        },
        &[],
        |m, _| m.tokens(busy) == 0,
        |s| (*s).to_string(),
    );
    assert!(ltl.satisfied);

    let refl = check_net_refinement(
        &graph,
        &graph,
        |t| Some(t.index()),
        |t| Some(t.index()),
        |_| false,
        |_| false,
        |_| false,
        |_| false,
    );
    assert!(refl.simulated);

    // Relaxing static priorities is an explicit OverApprox allowing `work` to fire.
    let (no_prio, prio_deg) = model.forget_priorities();
    assert_eq!(prio_deg.overall_kind(), ApproximationKind::OverApprox);
    let relaxed_graph = no_prio.explore_lpn(&AnalysisConfig::default());
    assert!(relaxed_graph.fired_transitions().contains(&work));

    // PNML supports Read/Inhibitor/Reset, but explicitly records dropped Broadcast & Priority.
    let (_pnml, _, pnml_deg) = PnmlCodec.export(&model).expect("PNML export");
    assert!(!pnml_deg.is_exact());

    println!(
        "lpn_extended_arcs: profile={:?}, prio_states={}, relaxed_states={}, pnml_approx={:?} ({} entries)",
        model.profiles.flags(),
        graph.state_count(),
        relaxed_graph.state_count(),
        pnml_deg.overall_kind(),
        pnml_deg.entries.len()
    );
}
