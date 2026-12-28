//! Labeled Petri Net (LPN) composing extended arcs and static priorities.
//!
//! Profile: `Pt | ExtendedArcs | Labeled | Priority`.
//! Run with: `cargo run --example lpn_extended_arcs`.

use unipn::{
    AnalysisConfig, ApproximationKind, CapacityPolicy, CtlFormula, ExternalCodec, LtlFormula,
    PnmlCodec, ProfileFlag, UniversalBuilder, check_ctl, check_ltl, check_net_refinement,
};

fn main() {
    let mut b = UniversalBuilder::new();

    let queue = b.add_bounded_place("queue", "Queue", 2, 2, CapacityPolicy::Reject);
    let gate = b.add_labeled_place("gate", "Gate", 1);
    let busy = b.add_labeled_place("busy", "Busy", 0);
    let archive = b.add_bounded_place("archive", "Archive", 0, 2, CapacityPolicy::Clamp);

    let urgent_drain = b.add_priority_transition("urgent_drain", "drain", 10);
    b.add_read(gate, urgent_drain, 1);
    b.add_inhibitor(busy, urgent_drain, 1);
    b.add_read(queue, urgent_drain, 1);
    b.add_broadcast(queue, urgent_drain, archive);

    let work = b.add_priority_transition("work", "work", 1);
    b.add_input(queue, work, 1);
    b.add_output(work, busy, 1);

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
    assert!(graph.fired_transitions().contains(&urgent_drain));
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

    let (no_prio, prio_deg) = model.forget_priorities();
    assert_eq!(prio_deg.overall_kind(), ApproximationKind::OverApprox);
    let relaxed_graph = no_prio.explore_lpn(&AnalysisConfig::default());
    assert!(relaxed_graph.fired_transitions().contains(&work));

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
