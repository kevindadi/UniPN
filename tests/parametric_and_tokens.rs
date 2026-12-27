use std::collections::BTreeMap;

use unipn::{
    ApproximationKind, ArcDataSpec, ArcDir, BackendVerdict, BoolExpr, BuiltinLpnBackend, CmpOp,
    ColorSort, ControlSub, DataVal, Expr, ExternalCodec, InputArcTerm, InstantiationError,
    Interval, ParamInterval, ParamSpec, PlaceRoleTag, PnBackend, PnmlCodec, ProfileFlag,
    QuerySpec, SymEndpoint, TimingSpec, TokenInit, TokenOutputTerm, UniversalArc, UniversalBuilder,
    UniversalPlace,
};

fn build_parametric_model() -> unipn::UniversalModel {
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
    let t = b.add_timed_transition(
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
        t,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::wildcard(Expr::param("k"))],
            ..Default::default()
        }),
    );
    b.add_arc(
        p_done,
        t,
        ArcDir::Output,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            output_terms: vec![TokenOutputTerm::unit_multiplicity(Expr::param("k"))],
            ..Default::default()
        }),
    );

    let mut pspec = ParamSpec::new();
    pspec.declare("N", ColorSort::Int { domain: Some((1, 10)) }, None);
    pspec.declare("k", ColorSort::Int { domain: Some((1, 5)) }, None);
    pspec.declare("lo", ColorSort::Int { domain: Some((0, 5)) }, Some(DataVal::int(1)));
    pspec.declare("hi", ColorSort::Int { domain: Some((0, 10)) }, None);
    pspec.symbolic_capacities.insert(p_done, Expr::param("cap"));
    pspec.declare("cap", ColorSort::Int { domain: Some((1, 20)) }, Some(DataVal::int(10)));
    pspec.add_constraint(BoolExpr::And(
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

    b.build_model().with_param_spec(pspec)
}

#[test]
fn unified_token_init_and_parametric_instantiation() {
    let model = build_parametric_model();
    assert!(model.profiles.contains(ProfileFlag::Parametric));
    assert_eq!(model.validate(), Ok(()));
    assert!(model.initial_count_marking().is_none());

    // Uninstantiated parametric model must report Incomplete / Unknown everywhere.
    let (_dropped, deg) = model.forget_parametric();
    assert_eq!(deg.overall_kind(), ApproximationKind::Incomplete);
    let backend_res = BuiltinLpnBackend::default().verify(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(backend_res.verdict, BackendVerdict::Unknown);
    assert_eq!(backend_res.degradations.overall_kind(), ApproximationKind::Incomplete);
    let (_, _, pnml_deg) = PnmlCodec.export(&model).unwrap();
    assert_eq!(pnml_deg.overall_kind(), ApproximationKind::Incomplete);

    // Valid valuation yields exact concrete model runnable on both LPN & DBM SCG.
    let val = BTreeMap::from([
        ("N".to_string(), DataVal::int(4)),
        ("k".to_string(), DataVal::int(2)),
        ("hi".to_string(), DataVal::int(3)),
    ]);
    let concrete = model.instantiate(&val).expect("valid instantiation");
    assert!(!concrete.profiles.contains(ProfileFlag::Parametric));
    assert_eq!(concrete.initial.0[0], TokenInit::Count(4));
    assert_eq!(concrete.net.place(unipn::PlaceId(1)).unwrap().kind.capacity, Some(10));
    assert_eq!(concrete.net.arcs()[0].weight, 2);
    assert_eq!(concrete.net.arcs()[1].weight, 2);
    assert_eq!(
        concrete.net.transitions[0].kind.timing.as_ref().unwrap().interval,
        Interval::closed(1, 3)
    );
    assert_eq!(concrete.explore_lpn(&Default::default()).state_count(), 3);

    #[cfg(feature = "timed")]
    {
        let (timed, _) = concrete.to_timed_skeleton();
        let scg = unipn::analysis::tpn::state_class_graph(
            &timed.net,
            timed.initial_count_marking().unwrap(),
            Default::default(),
            &Default::default(),
        )
        .unwrap();
        assert_eq!(scg.state_count(), 3);
    }

    // Missing parameter rejected.
    assert!(matches!(
        model.instantiate(&BTreeMap::new()),
        Err(InstantiationError::MissingParameter { .. })
    ));

    // Domain mismatch rejected.
    let mut bad_dom = val.clone();
    bad_dom.insert("N".to_string(), DataVal::int(99));
    assert!(matches!(
        model.instantiate(&bad_dom),
        Err(InstantiationError::TypeOrDomainMismatch { .. })
    ));

    // Constraint violation rejected (lo > hi).
    let mut bad_constraint = val;
    bad_constraint.insert("lo".to_string(), DataVal::int(5));
    bad_constraint.insert("hi".to_string(), DataVal::int(2));
    assert!(matches!(
        model.instantiate(&bad_constraint),
        Err(InstantiationError::ConstraintViolated { index: 0 })
    ));
}

#[cfg(feature = "json")]
#[test]
fn json_codec_v2_round_trips_count_bag_and_symbolic_marking() {
    use unipn::{JsonCodec, TokenBag, UNIPN_MODEL_SCHEMA};

    let mut b = UniversalBuilder::new();
    b.add_marked_place("c", UniversalPlace::labeled("Count"), 2);
    b.add_bag_place(
        "b",
        UniversalPlace::labeled("Bag"),
        TokenBag::from_tokens([DataVal::int(7), DataVal::int(7), DataVal::str("ok")]),
    );
    b.add_symbolic_place("s", UniversalPlace::labeled("Sym"), Expr::param("N"));
    let model = b.build_model();

    let (json, _, exp_deg) = JsonCodec.export(&model).unwrap();
    assert!(exp_deg.is_exact());
    assert!(json.contains(UNIPN_MODEL_SCHEMA));
    assert_eq!(UNIPN_MODEL_SCHEMA, "unipn-model/2");
    let (decoded, _, imp_deg) = JsonCodec.import(&json).unwrap();
    assert!(imp_deg.is_exact());
    assert_eq!(decoded, model);
}

#[test]
fn instantiate_preserves_siblings_and_rejects_unbound_param_and_forget_strips_data() {
    use unipn::{HigherOrderConfig, HigherOrderNetView};

    // 1. Sibling non-foldable term prevents dropping folded parametric multiplicity.
    let mut b = UniversalBuilder::new();
    let p0 = b.add_marked_place("p0", UniversalPlace::labeled("P0"), 3);
    let p1 = b.add_marked_place("p1", UniversalPlace::labeled("P1"), 0);
    let t = b.add_labeled_transition("t", "t");
    b.add_arc(
        p0,
        t,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![
                InputArcTerm::wildcard(Expr::param("k")),
                InputArcTerm::bind("x"),
            ],
            ..Default::default()
        }),
    );
    b.add_output(t, p1, 1);
    let mut pspec = ParamSpec::new();
    pspec.declare("k", ColorSort::Int { domain: Some((1, 3)) }, None);
    let model = b.build_model().with_param_spec(pspec);
    let inst = model
        .instantiate(&BTreeMap::from([("k".into(), DataVal::int(2))]))
        .unwrap();
    let spec = inst.net.arcs()[0].kind.data.as_ref().unwrap();
    assert_eq!(spec.input_patterns.len(), 2);

    // 2. Unbound Expr::Param in guard is rejected by instantiate() and cleared by forget_parametric().
    let mut ub = UniversalBuilder::new();
    let up0 = ub.add_marked_place("up0", UniversalPlace::labeled("UP0"), 1);
    let ut = ub.add_transition(
        "ut",
        unipn::UniversalTransition::labeled("ut").with_data(
            unipn::TransitionDataSpec::default().with_guard(BoolExpr::Cmp {
                op: CmpOp::Eq,
                lhs: Box::new(Expr::var("v")),
                rhs: Box::new(Expr::param("missing")),
            }),
        ),
    );
    ub.add_input(up0, ut, 1);
    let u_model = ub.build_model();
    assert!(matches!(
        u_model.instantiate(&BTreeMap::new()),
        Err(InstantiationError::MissingParameter { name }) if name == "missing"
    ));

    let (forgotten, deg) = u_model.forget_parametric();
    assert_eq!(deg.overall_kind(), ApproximationKind::Incomplete);
    assert!(!forgotten.profiles.contains(ProfileFlag::Parametric));
    assert!(HigherOrderNetView::new(&forgotten, HigherOrderConfig::default()).is_ok());
}
