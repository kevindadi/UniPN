//! Parametric Petri Net with symbolic markings, capacities, weights, and intervals.
//!
//! Profile: `Pt | Labeled | Time | Parametric`.
//! Demonstrates:
//! - Declaring `ParamSpec` domains, defaults, constraints, and `symbolic_capacities`
//! - Using `TokenInit::Symbolic` (`add_symbolic_place`), `ParamInterval`, and
//!   parametric arc multiplicities
//! - Refusing uninstantiated verification (`BackendVerdict::Unknown`, `Incomplete`)
//! - Rejecting invalid valuations (`InstantiationError::ConstraintViolated`)
//! - Instantiating into a concrete model verified by LPN, higher-order, and DBM SCG
//!
//! Run with: `cargo run --example parametric_net`.

use std::collections::BTreeMap;

use unipn::{
    AnalysisConfig, ApproximationKind, ArcDataSpec, ArcDir, BackendVerdict, BoolExpr,
    BuiltinLpnBackend, CmpOp, ColorSort, ControlSub, DataVal, Expr, HigherOrderConfig,
    InputArcTerm, InstantiationError, Interval, ParamInterval, ParamSpec, PlaceRoleTag, PnBackend,
    ProfileFlag, QuerySpec, SymEndpoint, TimingSpec, TokenInit, TokenOutputTerm, UniversalArc,
    UniversalBuilder, UniversalPlace,
};

fn main() {
    let mut b = UniversalBuilder::new();
    let p_start = b.add_symbolic_place(
        "start",
        UniversalPlace::labeled("Start").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        Expr::param("N"),
    );
    let p_done = b.add_marked_place(
        "done",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );

    let t_batch = b.add_timed_transition(
        "batch",
        "batch",
        TimingSpec::interval(Interval::unbounded(0)).with_param_interval(ParamInterval {
            lower: SymEndpoint::Expr(Expr::param("lo")),
            lower_open: false,
            upper: Some((SymEndpoint::Expr(Expr::param("hi")), false)),
        }),
    );
    b.add_arc(
        p_start,
        t_batch,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::wildcard(Expr::param("k"))],
            ..Default::default()
        }),
    );
    b.add_arc(
        p_done,
        t_batch,
        ArcDir::Output,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            output_terms: vec![TokenOutputTerm::unit_multiplicity(Expr::param("k"))],
            ..Default::default()
        }),
    );

    let mut params = ParamSpec::new();
    params.declare(
        "N",
        ColorSort::Int {
            domain: Some((1, 10)),
        },
        None,
    );
    params.declare(
        "k",
        ColorSort::Int {
            domain: Some((1, 5)),
        },
        None,
    );
    params.declare(
        "lo",
        ColorSort::Int {
            domain: Some((0, 5)),
        },
        Some(DataVal::int(1)),
    );
    params.declare(
        "hi",
        ColorSort::Int {
            domain: Some((0, 10)),
        },
        None,
    );
    params.declare(
        "cap",
        ColorSort::Int {
            domain: Some((1, 20)),
        },
        Some(DataVal::int(10)),
    );
    params.symbolic_capacities.insert(p_done, Expr::param("cap"));
    params.add_constraint(BoolExpr::And(
        Box::new(BoolExpr::Cmp {
            op: CmpOp::Le,
            lhs: Box::new(Expr::param("lo")),
            rhs: Box::new(Expr::param("hi")),
        }),
        Box::new(BoolExpr::Cmp {
            op: CmpOp::Ge,
            lhs: Box::new(Expr::param("N")),
            rhs: Box::new(Expr::param("k")),
        }),
    ));

    let model = b.build_model().with_param_spec(params);
    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Parametric));
    assert!(model.initial_count_marking().is_none());

    // Uninstantiated verification safely returns Unknown / Incomplete.
    let uninst = BuiltinLpnBackend::default().verify(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(uninst.verdict, BackendVerdict::Unknown);
    assert_eq!(
        uninst.degradations.overall_kind(),
        ApproximationKind::Incomplete
    );

    // Invalid valuation (lo=5 > hi=2) is rejected.
    let bad = BTreeMap::from([
        ("N".into(), DataVal::int(4)),
        ("k".into(), DataVal::int(2)),
        ("lo".into(), DataVal::int(5)),
        ("hi".into(), DataVal::int(2)),
    ]);
    assert!(matches!(
        model.instantiate(&bad),
        Err(InstantiationError::ConstraintViolated { index: 0 })
    ));

    // Valid valuation yields a concrete model runnable across all engines.
    let good = BTreeMap::from([
        ("N".into(), DataVal::int(4)),
        ("k".into(), DataVal::int(2)),
        ("hi".into(), DataVal::int(3)),
    ]);
    let concrete = model.instantiate(&good).expect("valid instantiation");
    assert!(!concrete.profiles.contains(ProfileFlag::Parametric));
    assert_eq!(concrete.initial.0[0], TokenInit::Count(4));

    let lpn_graph = concrete.explore_lpn(&AnalysisConfig::default());
    let ho_graph = concrete
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .expect("higher-order exploration");
    assert_eq!(lpn_graph.state_count(), 3);
    assert_eq!(ho_graph.state_count(), 3);

    #[cfg(feature = "timed")]
    {
        let (timed, _) = concrete.to_timed_skeleton();
        let scg = unipn::analysis::tpn::state_class_graph(
            &timed.net,
            timed.initial_count_marking().expect("concrete marking"),
            Default::default(),
            &Default::default(),
        )
        .expect("timed SCG");
        assert_eq!(scg.state_count(), 3);
        println!("  concrete timed scg_classes={}", scg.state_count());
    }

    println!(
        "parametric_net: sym_profile={:?}, uninst_verdict={:?}, concrete_profile={:?}, lpn_states={}, ho_states={}",
        model.profiles.flags(),
        uninst.verdict,
        concrete.profiles.flags(),
        lpn_graph.state_count(),
        ho_graph.state_count()
    );
}
