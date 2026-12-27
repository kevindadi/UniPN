//! Joint dense-time and higher-order (DPN / numeric-token CPN) state-class example.
//!
//! Profile: `Pt | ExtendedArcs | Labeled | Time | Color | Data`.
//! Demonstrates:
//! - Reasoning over dense-time intervals, data guards/updates, and numeric token
//!   bags simultaneously via `explore_timed_higher_order` (`TimedStateClass`)
//! - Exact verification via `BuiltinHigherOrderBackend` without dropping time,
//!   color, or data
//! - Contrasting with `forget_timing()` and `to_timed_skeleton()`, both of which
//!   over-approximate and admit the spurious `bad` state
//!
//! Run with: `cargo run --example timed_dpn_cpn`.

use std::collections::BTreeMap;

use unipn::analysis::tpn::{NewlyEnabled, state_class_graph};
use unipn::{
    AnalysisConfig, ApproximationKind, ArcDataSpec, ArcDir, BackendVerdict, BoolExpr,
    BuiltinHigherOrderBackend, CmpOp, ColorSort, ControlSub, DataStoreSpec, DataVal, Expr,
    HigherOrderConfig, InputArcTerm, Interval, Op, PlaceRoleTag, PnBackend, ProfileFlag, QuerySpec,
    TimingSpec, TokenBag, TokenOutputTerm, TransitionDataSpec, UniversalArc, UniversalBuilder,
    UniversalPlace, UniversalTransition, VarUpdate,
};

fn main() {
    let mut b = UniversalBuilder::new();
    let jobs = b.add_bag_place(
        "jobs",
        UniversalPlace::labeled("Jobs")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int {
                domain: Some((1, 10)),
            }),
        TokenBag::from_tokens([DataVal::int(4)]),
    );
    let monitor = b.add_marked_place(
        "monitor",
        UniversalPlace::labeled("Monitor").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let done = b.add_marked_place(
        "done",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let bad = b.add_marked_place(
        "bad",
        UniversalPlace::labeled("Bad").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );

    // Fast job handler binds numeric token `x`, updates `total += x`, and runs in [1, 2].
    let mut add_total = VarUpdate::new();
    add_total.insert(
        "total".into(),
        Expr::BinOp {
            op: Op::Add,
            lhs: Box::new(Expr::var("total")),
            rhs: Box::new(Expr::var("x")),
        },
    );
    let t_process = b.add_transition(
        "process",
        UniversalTransition::labeled("process")
            .with_timing(TimingSpec::interval(Interval::closed(1, 2)))
            .with_data(TransitionDataSpec::default().with_update(add_total)),
    );
    b.add_arc(
        jobs,
        t_process,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("x")],
            ..Default::default()
        }),
    );
    b.add_arc(
        done,
        t_process,
        ArcDir::Output,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            output_terms: vec![TokenOutputTerm::single(Expr::BinOp {
                op: Op::Mul,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::const_int(2)),
            })],
            ..Default::default()
        }),
    );

    // Watchdog fires in [5, 6] only if `total < 4`; joint Time + Data proves it unreachable.
    let t_timeout = b.add_transition(
        "timeout",
        UniversalTransition::labeled("timeout")
            .with_timing(TimingSpec::interval(Interval::closed(5, 6)))
            .with_data(TransitionDataSpec::default().with_guard(BoolExpr::Cmp {
                op: CmpOp::Lt,
                lhs: Box::new(Expr::var("total")),
                rhs: Box::new(Expr::const_int(4)),
            })),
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

    // Dropping either axis yields OverApprox and spuriously reaches `bad`.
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
