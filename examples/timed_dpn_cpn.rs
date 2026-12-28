//! Joint dense-time and higher-order (DPN / numeric-token CPN) state-class example.
//!
//! Profile: `Pt | ExtendedArcs | Labeled | Time | Color | Data`.
//! Run with: `cargo run --example timed_dpn_cpn`.

use std::collections::BTreeMap;

use unipn::analysis::tpn::{NewlyEnabled, state_class_graph};
use unipn::{
    AnalysisConfig, ApproximationKind, ArcDataSpec, ArcDir, BackendVerdict, BoolExpr,
    BuiltinHigherOrderBackend, CmpOp, ColorSort, DataStoreSpec, DataVal, Expr, HigherOrderConfig,
    InputArcTerm, Interval, Op, PnBackend, ProfileFlag, QuerySpec, TimingSpec, TokenBag,
    TokenOutputTerm, TransitionDataSpec, UniversalBuilder, VarUpdate,
};

fn main() {
    let mut b = UniversalBuilder::new();
    let jobs = b.add_bag_place("jobs", "Jobs".into(), TokenBag::from_tokens([DataVal::int(4)]));
    b.place_mut(jobs).unwrap().ext.color_sort = Some(ColorSort::Int {
        domain: Some((1, 10)),
    });
    let monitor = b.add_labeled_place("monitor", "Monitor", 1);
    let done = b.add_labeled_place("done", "Done", 0);
    let bad = b.add_labeled_place("bad", "Bad", 0);

    let mut add_total = VarUpdate::new();
    add_total.insert(
        "total".into(),
        Expr::BinOp {
            op: Op::Add,
            lhs: Box::new(Expr::var("total")),
            rhs: Box::new(Expr::var("x")),
        },
    );
    let t_process = b.add_timed_transition(
        "process",
        "process",
        TimingSpec::interval(Interval::closed(1, 2)),
    );
    b.set_transition_data(t_process, TransitionDataSpec::default().with_update(add_total));
    b.add_data_arc(
        jobs,
        t_process,
        ArcDir::Input,
        1,
        ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("x")],
            ..Default::default()
        },
    );
    b.add_data_arc(
        done,
        t_process,
        ArcDir::Output,
        1,
        ArcDataSpec {
            output_terms: vec![TokenOutputTerm::single(Expr::BinOp {
                op: Op::Mul,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::const_int(2)),
            })],
            ..Default::default()
        },
    );

    let t_timeout = b.add_timed_transition(
        "timeout",
        "timeout",
        TimingSpec::interval(Interval::closed(5, 6)),
    );
    b.set_transition_data(
        t_timeout,
        TransitionDataSpec::default().with_guard(BoolExpr::Cmp {
            op: CmpOp::Lt,
            lhs: Box::new(Expr::var("total")),
            rhs: Box::new(Expr::const_int(4)),
        }),
    );
    b.add_input(monitor, t_timeout, 1);
    b.add_output(t_timeout, bad, 1);

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("total".into(), DataVal::int(0));
    store.domains.insert("total".into(), (0, 20));
    let model = b.build_model().with_data_store(store);

    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Time));
    assert!(model.profiles.contains(ProfileFlag::Color));
    assert!(model.profiles.contains(ProfileFlag::Data));

    let joint = model
        .explore_timed_higher_order(
            &AnalysisConfig::default(),
            HigherOrderConfig::default(),
            NewlyEnabled::Atomic,
        )
        .expect("joint timed higher-order SCG");
    assert!(
        !joint
            .states
            .iter()
            .any(|sc| sc.state.marking[bad].total_count() > 0)
    );
    assert!(
        joint
            .states
            .iter()
            .any(|sc| sc.state.marking[done].contains(&DataVal::int(8), 1))
    );

    let backend = BuiltinHigherOrderBackend::default();
    let reach_bad = backend.verify(
        &model,
        &QuerySpec::ReachableMarking {
            required_tokens: BTreeMap::from([(bad, 1)]),
        },
    );
    assert_eq!(reach_bad.verdict, BackendVerdict::Violated);
    assert!(reach_bad.degradations.is_exact());

    let (untimed, time_deg) = model.forget_timing();
    assert_eq!(time_deg.overall_kind(), ApproximationKind::OverApprox);
    let untimed_g = untimed
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .expect("untimed higher-order graph");
    assert!(
        untimed_g
            .states
            .iter()
            .any(|s| s.marking[bad].total_count() > 0)
    );

    let (skel, skel_deg) = model.to_timed_skeleton();
    assert_eq!(skel_deg.overall_kind(), ApproximationKind::OverApprox);
    let skel_g = state_class_graph(
        &skel.net,
        skel.initial_count_marking().expect("concrete marking"),
        Default::default(),
        &AnalysisConfig::default(),
    )
    .expect("timed skeleton SCG");
    assert!(skel_g.states.iter().any(|sc| sc.marking.tokens(bad) > 0));

    println!(
        "timed_dpn_cpn: profile={:?}, joint_classes={}, reach_bad={:?} (exact={}), untimed_bad=true, skel_bad=true",
        model.profiles.flags(),
        joint.state_count(),
        reach_bad.verdict,
        reach_bad.degradations.is_exact()
    );
}
