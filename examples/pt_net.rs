//! Ordinary Place/Transition (P/T) mutual-exclusion net (`ProfileFlag::Pt`).
//!
//! Run with: `cargo run --example pt_net` (also works with `--no-default-features`).

use unipn::analysis::invariants::{
    FarkasLimits, InvariantStatus, p_invariant_status, p_semiflows, t_semiflows,
};
use unipn::{
    AnalysisConfig, ApproximationKind, BuiltinLpnBackend, ExternalCodec, LolaCodec, PnBackend,
    PnmlCodec, ProfileFlag, QuerySpec, UnipnProfile, UniversalBuilder,
};

fn main() {
    let mut b = UniversalBuilder::new();

    // Bare places/transitions (empty labels) infer strictly `Pt`.
    let idle_a = b.add_labeled_place("idle_a", "", 1);
    let cs_a = b.add_labeled_place("cs_a", "", 0);
    let idle_b = b.add_labeled_place("idle_b", "", 1);
    let cs_b = b.add_labeled_place("cs_b", "", 0);
    let mutex = b.add_labeled_place("mutex", "", 1);

    let enter_a = b.add_labeled_transition("enter_a", "");
    let exit_a = b.add_labeled_transition("exit_a", "");
    let enter_b = b.add_labeled_transition("enter_b", "");
    let exit_b = b.add_labeled_transition("exit_b", "");

    b.add_input(idle_a, enter_a, 1);
    b.add_input(mutex, enter_a, 1);
    b.add_output(enter_a, cs_a, 1);
    b.add_input(cs_a, exit_a, 1);
    b.add_output(exit_a, idle_a, 1);
    b.add_output(exit_a, mutex, 1);

    b.add_input(idle_b, enter_b, 1);
    b.add_input(mutex, enter_b, 1);
    b.add_output(enter_b, cs_b, 1);
    b.add_input(cs_b, exit_b, 1);
    b.add_output(exit_b, idle_b, 1);
    b.add_output(exit_b, mutex, 1);

    let model = b.build_model();
    assert_eq!(model.validate(), Ok(()));
    assert_eq!(model.profiles, UnipnProfile::PT);
    assert!(!model.profiles.contains(ProfileFlag::Labeled));

    let m0 = model
        .initial_count_marking()
        .expect("P/T net has concrete count marking");
    let p_flows = p_semiflows(&model.net, FarkasLimits::default()).expect("P-semiflows");
    let t_flows = t_semiflows(&model.net, FarkasLimits::default()).expect("T-semiflows");
    assert_eq!(p_flows.len(), 3);
    assert_eq!(t_flows.len(), 2);
    for flow in &p_flows {
        assert_eq!(
            p_invariant_status(&model.net, flow, &m0),
            InvariantStatus::Holds
        );
    }

    let graph = model.explore_lpn(&AnalysisConfig::default());
    assert_eq!(graph.state_count(), 3);
    assert!(
        graph
            .states
            .iter()
            .all(|s| s.tokens(cs_a) + s.tokens(cs_b) <= 1)
    );

    let verdict = BuiltinLpnBackend::default().verify(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(verdict.verdict, unipn::BackendVerdict::Satisfied);
    assert!(verdict.degradations.is_exact());

    let (lola, _, lola_deg) = LolaCodec.export(&model).expect("LoLA export");
    let (pnml, _, pnml_deg) = PnmlCodec.export(&model).expect("PNML export");
    assert_eq!(lola_deg.overall_kind(), ApproximationKind::Exact);
    assert_eq!(pnml_deg.overall_kind(), ApproximationKind::Exact);

    println!(
        "pt_net: profile={:?}, states={}, p_semiflows={}, t_semiflows={}, verdict={:?}, lola_bytes={}, pnml_bytes={}",
        model.profiles.flags(),
        graph.state_count(),
        p_flows.len(),
        t_flows.len(),
        verdict.verdict,
        lola.len(),
        pnml.len()
    );
}
