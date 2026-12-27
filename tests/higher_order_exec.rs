use std::collections::BTreeMap;

use unipn::{
    AnalysisConfig, ArcDataSpec, ArcDir, BackendVerdict, BoolExpr, BuiltinHigherOrderBackend,
    CmpOp, ColorSort, ControlSub, DataStoreSpec, DataVal, Expr, HigherOrderConfig, InputArcTerm,
    Interval, LtlFormula, Op, ParamInterval, ParamSpec, PlaceRoleTag, PnBackend, QuerySpec,
    SymEndpoint, TimingSpec, TokenBag, TokenOutputTerm, TransitionDataSpec, UniversalArc,
    UniversalBuilder, UniversalPlace, UniversalTransition, Val, VarUpdate, CtlFormula, check_ctl,
    check_ltl, check_net_refinement,
};

#[test]
fn dpn_executes_guards_updates_and_detects_guard_deadlock_exactly() {
    let mut b = UniversalBuilder::new();
    let active = b.add_marked_place(
        "active",
        UniversalPlace::labeled("Active").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let done = b.add_marked_place(
        "done",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let mut inc_upd = VarUpdate::new();
    inc_upd.insert(
        "x".into(),
        Expr::BinOp {
            op: Op::Add,
            lhs: Box::new(Expr::var("x")),
            rhs: Box::new(Expr::const_int(1)),
        },
    );
    let t_inc = b.add_transition(
        "inc",
        UniversalTransition::labeled("inc").with_data(
            TransitionDataSpec::default()
                .with_guard(BoolExpr::Cmp {
                    op: CmpOp::Lt,
                    lhs: Box::new(Expr::var("x")),
                    rhs: Box::new(Expr::const_int(3)),
                })
                .with_update(inc_upd),
        ),
    );
    let t_finish = b.add_transition(
        "finish",
        UniversalTransition::labeled("finish").with_data(TransitionDataSpec::default().with_guard(
            BoolExpr::Cmp {
                op: CmpOp::Eq,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::const_int(3)),
            },
        )),
    );
    b.add_input(active, t_inc, 1);
    b.add_output(t_inc, active, 1);
    b.add_input(active, t_finish, 1);
    b.add_output(t_finish, done, 1);

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("x".into(), DataVal::int(0));
    store.domains.insert("x".into(), (0, 3));
    let model = b.build_model().with_data_store(store);

    let graph = model
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();
    // x = 0, 1, 2, 3 while active + terminal done at x = 3
    assert_eq!(graph.state_count(), 5);

    let backend = BuiltinHigherOrderBackend::default();
    let dl = backend.verify(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(dl.verdict, BackendVerdict::Satisfied);
    assert!(dl.degradations.is_exact());

    // Now require x == 4 on finish -> guard-induced deadlock caught with trace.
    let mut dead_model = model;
    dead_model.net.transitions[t_finish.index()].kind.data = Some(
        TransitionDataSpec::default().with_guard(BoolExpr::Cmp {
            op: CmpOp::Eq,
            lhs: Box::new(Expr::var("x")),
            rhs: Box::new(Expr::const_int(4)),
        }),
    );
    let dead_res = backend.verify(&dead_model, &QuerySpec::DeadlockFreedom);
    assert_eq!(dead_res.verdict, BackendVerdict::Violated);
    assert_eq!(dead_res.witness.len(), 3);
    assert!(dead_res.degradations.is_exact());
}

#[test]
fn numeric_token_cpn_binds_computes_broadcasts_and_model_checks() {
    let mut b = UniversalBuilder::new();
    let p_a = b.add_bag_place(
        "p_a",
        UniversalPlace::labeled("A")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int { domain: Some((0, 10)) }),
        TokenBag::from_tokens([DataVal::int(2), DataVal::int(5)]),
    );
    let p_b = b.add_bag_place(
        "p_b",
        UniversalPlace::labeled("B")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int { domain: Some((0, 10)) }),
        TokenBag::singleton(DataVal::int(3)),
    );
    let p_sum = b.add_marked_place(
        "p_sum",
        UniversalPlace::labeled("Sum")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int { domain: Some((0, 20)) }),
        0,
    );
    let p_done = b.add_marked_place(
        "p_done",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );

    let t_add = b.add_transition(
        "add",
        UniversalTransition::labeled("add").with_data(TransitionDataSpec::default().with_guard(
            BoolExpr::Cmp {
                op: CmpOp::Gt,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::Lit(Val::int(1))),
            },
        )),
    );
    b.add_arc(
        p_a,
        t_add,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("x")],
            ..Default::default()
        }),
    );
    b.add_arc(
        p_b,
        t_add,
        ArcDir::Read,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("y")],
            ..Default::default()
        }),
    );
    b.add_arc(
        p_sum,
        t_add,
        ArcDir::Output,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            output_terms: vec![TokenOutputTerm::single(Expr::BinOp {
                op: Op::Add,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::var("y")),
            })],
            ..Default::default()
        }),
    );

    let t_flush = b.add_labeled_transition("flush", "flush");
    b.add_broadcast(p_sum, t_flush, p_done);
    b.add_arc(
        p_sum,
        t_flush,
        ArcDir::Read,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::wildcard(Expr::const_int(1))],
            ..Default::default()
        }),
    );

    let model = b.build_model();
    let graph = model
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();

    // Distinct bindings x=2,y=3 -> 5 and x=5,y=3 -> 8 must appear in fired actions.
    let fired = graph.fired_actions();
    assert!(fired.iter().any(|m| m.binding.get("x") == Some(&DataVal::int(2))));
    assert!(fired.iter().any(|m| m.binding.get("x") == Some(&DataVal::int(5))));

    // Broadcast must transfer numeric tokens intact into p_done.
    assert!(
        graph
            .states
            .iter()
            .any(|s| s.marking[p_done].contains(&DataVal::int(5), 1)
                && s.marking[p_done].contains(&DataVal::int(8), 1))
    );

    // Run generic CTL, LTL, and stuttering refinement directly on HigherOrderState graph.
    let ctl = check_ctl(
        &graph,
        &CtlFormula::Ef {
            arg: Box::new(CtlFormula::Atom { atom: 8i64 }),
        },
        |s, target| s.marking[p_sum].contains(&DataVal::int(*target), 1),
        |v| format!("sum_has_{v}"),
    );
    assert!(ctl.satisfied);

    let ltl = check_ltl(
        &graph,
        &LtlFormula::Eventually {
            arg: Box::new(LtlFormula::Atom { atom: 5i64 }),
        },
        &[],
        |s, target| s.marking[p_sum].contains(&DataVal::int(*target), 1),
        |v| format!("sum_has_{v}"),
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
}

#[test]
fn parametric_model_instantiates_into_higher_order_and_timed_verification() {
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
        "step",
        "step",
        TimingSpec::interval(Interval::unbounded(0)).with_param_interval(ParamInterval {
            lower: SymEndpoint::Expr(Expr::param("lo")),
            lower_open: false,
            upper: Some((SymEndpoint::Expr(Expr::param("hi")), false)),
        }),
    );
    b.add_input(p_start, t, 1);
    b.add_output(t, p_done, 1);

    let mut pspec = ParamSpec::new();
    pspec.declare("N", ColorSort::Int { domain: Some((1, 5)) }, None);
    pspec.declare("lo", ColorSort::Int { domain: Some((0, 3)) }, None);
    pspec.declare("hi", ColorSort::Int { domain: Some((0, 5)) }, None);
    let param_model = b.build_model().with_param_spec(pspec);

    // Uninstantiated parametric model must return Unknown from BuiltinHigherOrderBackend.
    let backend = BuiltinHigherOrderBackend::default();
    let unk = backend.verify(&param_model, &QuerySpec::DeadlockFreedom);
    assert_eq!(unk.verdict, BackendVerdict::Unknown);

    // Instantiate and verify both discrete higher-order and dense-time SCG.
    let concrete = param_model
        .instantiate(&BTreeMap::from([
            ("N".into(), DataVal::int(2)),
            ("lo".into(), DataVal::int(1)),
            ("hi".into(), DataVal::int(2)),
        ]))
        .unwrap();
    let bound = backend.verify(&concrete, &QuerySpec::PlaceBound { place: p_done });
    assert_eq!(bound.verdict, BackendVerdict::Satisfied);
    assert_eq!(bound.summary, "max_tokens=2");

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
}

#[test]
fn clamping_over_capacity_broadcast_matches_universal_net() {
    let mut b = UniversalBuilder::new();
    let target = b.add_bounded_place("target", "Target", 2, 1, unipn::CapacityPolicy::Clamp);
    let src = b.add_marked_place("src", UniversalPlace::labeled("Src"), 1);
    let t = b.add_labeled_transition("bcast", "bcast");
    b.add_broadcast(src, t, target);
    let model = b.build_model();

    let disc = model.explore_lpn(&AnalysisConfig::default());
    let ho = model
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();
    let disc_set: std::collections::BTreeSet<_> = disc.states.iter().cloned().collect();
    let ho_set: std::collections::BTreeSet<_> = ho.states.iter().map(|s| s.count_marking()).collect();
    assert_eq!(ho_set, disc_set);
    assert!(ho.states.iter().any(|s| s.marking[target].total_count() == 1));
}
