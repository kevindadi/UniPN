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
    assert!(bound.degradations.is_exact());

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

#[cfg(feature = "timed")]
#[test]
fn timed_dpn_joint_exploration_beats_separate_abstractions() {
    use unipn::analysis::tpn::{NewlyEnabled, state_class_graph};
    use unipn::ApproximationKind;

    let mut b = UniversalBuilder::new();
    let p_fast = b.add_marked_place(
        "p_fast",
        UniversalPlace::labeled("Fast").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let p_slow = b.add_marked_place(
        "p_slow",
        UniversalPlace::labeled("Slow").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let p_done = b.add_marked_place(
        "p_done",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let p_bad = b.add_marked_place(
        "p_bad",
        UniversalPlace::labeled("Bad").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );

    // Fast path fires in [1, 2] and sets data variable `flag = 1`.
    let mut set_flag = VarUpdate::new();
    set_flag.insert("flag".into(), Expr::const_int(1));
    let t_fast = b.add_transition(
        "fast",
        UniversalTransition::labeled("fast")
            .with_timing(TimingSpec::interval(Interval::closed(1, 2)))
            .with_data(TransitionDataSpec::default().with_update(set_flag)),
    );
    // Slow timeout fires in [5, 6] only while `flag == 0`.
    let t_bad = b.add_transition(
        "timeout_bad",
        UniversalTransition::labeled("timeout_bad")
            .with_timing(TimingSpec::interval(Interval::closed(5, 6)))
            .with_data(TransitionDataSpec::default().with_guard(BoolExpr::Cmp {
                op: CmpOp::Eq,
                lhs: Box::new(Expr::var("flag")),
                rhs: Box::new(Expr::const_int(0)),
            })),
    );
    // Safe completion fires in [5, 6] when `flag == 1`.
    let t_ok = b.add_transition(
        "finish_ok",
        UniversalTransition::labeled("finish_ok")
            .with_timing(TimingSpec::interval(Interval::closed(5, 6)))
            .with_data(TransitionDataSpec::default().with_guard(BoolExpr::Cmp {
                op: CmpOp::Eq,
                lhs: Box::new(Expr::var("flag")),
                rhs: Box::new(Expr::const_int(1)),
            })),
    );

    b.add_input(p_fast, t_fast, 1);
    b.add_input(p_slow, t_bad, 1);
    b.add_output(t_bad, p_bad, 1);
    b.add_input(p_slow, t_ok, 1);
    b.add_output(t_ok, p_done, 1);

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("flag".into(), DataVal::int(0));
    store.domains.insert("flag".into(), (0, 1));
    let model = b.build_model().with_data_store(store);

    // Joint Time + Data SCG proves `bad` unreachable and deadlock-free exactly.
    let joint = model
        .explore_timed_higher_order(
            &AnalysisConfig::default(),
            HigherOrderConfig::default(),
            NewlyEnabled::Atomic,
        )
        .unwrap();
    assert!(!joint.states.iter().any(|sc| sc.state.marking[p_bad].total_count() > 0));
    assert!(joint.states.iter().any(|sc| sc.state.marking[p_done].total_count() > 0));

    let backend = BuiltinHigherOrderBackend::default();
    let dl = backend.verify(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(dl.verdict, BackendVerdict::Satisfied);
    assert!(dl.degradations.is_exact());

    let reach_bad = backend.verify(
        &model,
        &QuerySpec::ReachableMarking {
            required_tokens: BTreeMap::from([(p_bad, 1)]),
        },
    );
    assert_eq!(reach_bad.verdict, BackendVerdict::Violated);
    assert!(reach_bad.degradations.is_exact());

    // Separate abstractions both over-approximate and spuriously reach `bad`.
    let (untimed, time_deg) = model.forget_timing();
    assert_eq!(time_deg.overall_kind(), ApproximationKind::OverApprox);
    let untimed_g = untimed
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();
    assert!(untimed_g.states.iter().any(|s| s.marking[p_bad].total_count() > 0));

    let (skel, skel_deg) = model.to_timed_skeleton();
    assert_eq!(skel_deg.overall_kind(), ApproximationKind::OverApprox);
    let skel_g = state_class_graph(
        &skel.net,
        skel.initial_count_marking().unwrap(),
        Default::default(),
        &AnalysisConfig::default(),
    )
    .unwrap();
    assert!(skel_g.states.iter().any(|sc| sc.marking.tokens(p_bad) > 0));
}

#[cfg(feature = "timed")]
#[test]
fn timed_cpn_binding_level_clocks_and_intermediate_vs_atomic() {
    use unipn::analysis::tpn::{NewlyEnabled, TimedHigherOrderSpace};

    let mut b = UniversalBuilder::new();
    let p_in = b.add_bag_place(
        "p_in",
        UniversalPlace::labeled("In")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int { domain: Some((0, 10)) }),
        TokenBag::from_tokens([DataVal::int(2), DataVal::int(5)]),
    );
    let p_out = b.add_marked_place(
        "p_out",
        UniversalPlace::labeled("Out").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t_proc = b.add_timed_transition(
        "proc",
        "proc",
        TimingSpec::interval(Interval::closed(1, 3)),
    );
    b.add_arc(
        p_in,
        t_proc,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("x")],
            ..Default::default()
        }),
    );
    b.add_arc(
        p_out,
        t_proc,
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
    let model = b.build_model();

    let space = TimedHigherOrderSpace::new(
        &model,
        HigherOrderConfig::default(),
        NewlyEnabled::Atomic,
    )
    .unwrap();
    let init = space.initial_class().unwrap();
    assert_eq!(init.instances().len(), 2);
    for mode in init.instances() {
        assert_eq!(init.firing_interval(mode), Some(Interval::closed(1, 3)));
    }

    let atomic = model
        .explore_timed_higher_order(
            &AnalysisConfig::default(),
            HigherOrderConfig::default(),
            NewlyEnabled::Atomic,
        )
        .unwrap();
    let inter = model
        .explore_timed_higher_order(
            &AnalysisConfig::default(),
            HigherOrderConfig::default(),
            NewlyEnabled::Intermediate,
        )
        .unwrap();
    assert!(atomic.states.iter().any(|sc| {
        sc.state.marking[p_out].contains(&DataVal::int(4), 1)
            && sc.state.marking[p_out].contains(&DataVal::int(10), 1)
    }));
    assert!(inter.states.iter().any(|sc| {
        sc.state.marking[p_out].contains(&DataVal::int(4), 1)
            && sc.state.marking[p_out].contains(&DataVal::int(10), 1)
    }));

    // Verify Intermediate resets a conflicting transition that re-enables itself via output.
    let mut c = UniversalBuilder::new();
    let shared = c.add_marked_place("shared", UniversalPlace::labeled("Shared"), 1);
    let done_a = c.add_marked_place("done_a", UniversalPlace::labeled("DoneA"), 0);
    let done_b = c.add_marked_place("done_b", UniversalPlace::labeled("DoneB"), 0);
    let ta = c.add_timed_transition("ta", "ta", TimingSpec::interval(Interval::closed(1, 1)));
    let tb = c.add_timed_transition("tb", "tb", TimingSpec::interval(Interval::closed(1, 4)));
    c.add_input(shared, ta, 1);
    c.add_output(ta, shared, 1);
    c.add_output(ta, done_a, 1);
    c.add_input(shared, tb, 1);
    c.add_output(tb, done_b, 1);
    let conflict = c.build_model();

    let g_atomic = conflict
        .explore_timed_higher_order(
            &AnalysisConfig { max_states: 16, ..AnalysisConfig::default() },
            HigherOrderConfig::default(),
            NewlyEnabled::Atomic,
        )
        .unwrap();
    let g_inter = conflict
        .explore_timed_higher_order(
            &AnalysisConfig { max_states: 16, ..AnalysisConfig::default() },
            HigherOrderConfig::default(),
            NewlyEnabled::Intermediate,
        )
        .unwrap();
    // Under Atomic, `tb` keeps its remaining clock [0, 3] and can fire; under
    // Intermediate, `ta` consuming `shared` temporarily disables `tb`, resetting it to [1, 4].
    let tb_mode = unipn::FiredMode::plain(tb);
    let ta_mode = unipn::FiredMode::plain(ta);
    let after_ta_atomic = g_atomic
        .edges
        .iter()
        .find(|&&(src, _, ref a)| src == 0 && a == &ta_mode)
        .map(|&(_, dst, _)| &g_atomic.states[dst])
        .unwrap();
    let after_ta_inter = g_inter
        .edges
        .iter()
        .find(|&&(src, _, ref a)| src == 0 && a == &ta_mode)
        .map(|&(_, dst, _)| &g_inter.states[dst])
        .unwrap();
    assert_eq!(
        after_ta_atomic.firing_interval(&tb_mode),
        Some(Interval::closed(0, 3))
    );
    assert_eq!(
        after_ta_inter.firing_interval(&tb_mode),
        Some(Interval::closed(1, 4))
    );
}

#[test]
fn wildcard_nondeterminism_dynamic_multiplicity_and_broadcast_sort() {
    // 1. Consuming Wildcard(1) on {Int(1), Int(2)} explores BOTH {Int(1)} and {Int(2)}.
    let mut b = UniversalBuilder::new();
    let p = b.add_bag_place(
        "p",
        UniversalPlace::labeled("P").with_color_sort(ColorSort::Int {
            domain: Some((0, 10)),
        }),
        TokenBag::from_tokens([DataVal::int(1), DataVal::int(2)]),
    );
    let out = b.add_marked_place("out", UniversalPlace::labeled("Out"), 0);
    let t = b.add_labeled_transition("t", "take");
    b.add_arc(
        p,
        t,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::wildcard(Expr::const_int(1))],
            ..Default::default()
        }),
    );
    b.add_output(t, out, 1);
    let g = b
        .build_model()
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();
    assert!(g.states.iter().any(|s| s.marking[p].total_count() == 1 && s.marking[p].contains(&DataVal::int(1), 1)));
    assert!(g.states.iter().any(|s| s.marking[p].total_count() == 1 && s.marking[p].contains(&DataVal::int(2), 1)));

    // 2. [Wildcard(1), Exact(Int(1))] on {Int(1), Int(2)} must fire without spurious deadlock.
    let mut b2 = UniversalBuilder::new();
    let p2 = b2.add_bag_place(
        "p2",
        UniversalPlace::labeled("P2").with_color_sort(ColorSort::Int {
            domain: Some((0, 10)),
        }),
        TokenBag::from_tokens([DataVal::int(1), DataVal::int(2)]),
    );
    let done2 = b2.add_marked_place(
        "done2",
        UniversalPlace::labeled("Done2").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t2 = b2.add_labeled_transition("t2", "pair");
    b2.add_arc(
        p2,
        t2,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![
                InputArcTerm::wildcard(Expr::const_int(1)),
                InputArcTerm::exact(DataVal::int(1)),
            ],
            ..Default::default()
        }),
    );
    b2.add_output(t2, done2, 1);
    let g2 = b2
        .build_model()
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();
    assert!(g2.states.iter().any(|s| s.marking[done2].total_count() == 1));

    // 3. Dynamic multiplicity referencing a variable bound by a LATER arc works regardless of order.
    let mut b3 = UniversalBuilder::new();
    let pool = b3.add_marked_place("pool", UniversalPlace::labeled("Pool"), 3);
    let key = b3.add_bag_place(
        "key",
        UniversalPlace::labeled("Key").with_color_sort(ColorSort::Int {
            domain: Some((1, 5)),
        }),
        TokenBag::singleton(DataVal::int(2)),
    );
    let dst = b3.add_marked_place("dst", UniversalPlace::labeled("Dst"), 0);
    let t3 = b3.add_labeled_transition("t3", "dyn_take");
    // Dynamic multiplicity arc added BEFORE the Bind("k") arc!
    b3.add_arc(
        pool,
        t3,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::wildcard(Expr::var("k"))],
            ..Default::default()
        }),
    );
    b3.add_arc(
        key,
        t3,
        ArcDir::Read,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("k")],
            ..Default::default()
        }),
    );
    b3.add_output(t3, dst, 1);
    let g3 = b3
        .build_model()
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();
    assert!(g3.states.iter().any(|s| s.marking[pool].total_count() == 1 && s.marking[dst].total_count() == 1));

    // 4. Broadcast enforces destination ColorSort.
    let mut b4 = UniversalBuilder::new();
    let src4 = b4.add_bag_place(
        "src4",
        UniversalPlace::labeled("Src4").with_color_sort(ColorSort::Int {
            domain: Some((0, 10)),
        }),
        TokenBag::singleton(DataVal::int(9)),
    );
    let dst4 = b4.add_marked_place(
        "dst4",
        UniversalPlace::labeled("Dst4").with_color_sort(ColorSort::Int {
            domain: Some((0, 5)),
        }),
        0,
    );
    let t4 = b4.add_labeled_transition("t4", "bcast_sort");
    b4.add_broadcast(src4, t4, dst4);
    let g4 = b4
        .build_model()
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .unwrap();
    assert_eq!(g4.state_count(), 1);
    assert_eq!(g4.states[0].marking[dst4].total_count(), 0);
}

#[test]
fn backend_tracks_binding_cap_unknown_guard_and_domain_policies() {
    use unipn::{ApproximationKind, DomainOverflowPolicy};

    // 1. GuardResult::Unknown (x == 1 && x == 2 with x = Unknown) downgrades to OverApprox.
    let mut ub = UniversalBuilder::new();
    let p0 = ub.add_marked_place(
        "p0",
        UniversalPlace::labeled("P0").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let p1 = ub.add_marked_place(
        "p1",
        UniversalPlace::labeled("P1").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let tu = ub.add_transition(
        "tu",
        UniversalTransition::labeled("tu").with_data(TransitionDataSpec::default().with_guard(
            BoolExpr::And(
                Box::new(BoolExpr::Cmp {
                    op: CmpOp::Eq,
                    lhs: Box::new(Expr::var("x")),
                    rhs: Box::new(Expr::const_int(1)),
                }),
                Box::new(BoolExpr::Cmp {
                    op: CmpOp::Eq,
                    lhs: Box::new(Expr::var("x")),
                    rhs: Box::new(Expr::const_int(2)),
                }),
            ),
        )),
    );
    ub.add_input(p0, tu, 1);
    ub.add_output(tu, p1, 1);
    let mut store = DataStoreSpec::new();
    store.init_vars.insert("x".into(), DataVal::Unknown);
    let u_model = ub.build_model().with_data_store(store);
    let res_u = BuiltinHigherOrderBackend::default().verify(
        &u_model,
        &QuerySpec::ReachableMarking {
            required_tokens: BTreeMap::from([(p1, 1)]),
        },
    );
    assert_eq!(res_u.verdict, BackendVerdict::Unknown);
    assert_eq!(res_u.degradations.overall_kind(), ApproximationKind::OverApprox);

    // 2. Binding cap hit after guard filtering marks truncated + Incomplete -> Unknown.
    let mut cb = UniversalBuilder::new();
    let src = cb.add_bag_place(
        "src",
        UniversalPlace::labeled("Src").with_color_sort(ColorSort::Int {
            domain: Some((0, 10)),
        }),
        TokenBag::from_tokens([DataVal::int(1), DataVal::int(2), DataVal::int(3)]),
    );
    let dst = cb.add_marked_place("dst", UniversalPlace::labeled("Dst"), 0);
    let tc = cb.add_labeled_transition("tc", "pick");
    cb.add_arc(
        src,
        tc,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("x")],
            ..Default::default()
        }),
    );
    cb.add_output(tc, dst, 1);
    let cap_model = cb.build_model();
    let cap_backend = BuiltinHigherOrderBackend::new(
        AnalysisConfig::default(),
        HigherOrderConfig {
            max_bindings_per_transition: 1,
            ..HigherOrderConfig::default()
        },
    );
    let cap_res = cap_backend.verify(&cap_model, &QuerySpec::DeadlockFreedom);
    assert_eq!(cap_res.verdict, BackendVerdict::Unknown);
    assert_eq!(cap_res.degradations.overall_kind(), ApproximationKind::Incomplete);

    // 3. DomainOverflowPolicy::Clamp stays Exact, while Unknown widens to OverApprox.
    let mut db = UniversalBuilder::new();
    let dp0 = db.add_marked_place(
        "dp0",
        UniversalPlace::labeled("DP0").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let dp1 = db.add_marked_place(
        "dp1",
        UniversalPlace::labeled("DP1").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let mut ovf = VarUpdate::new();
    ovf.insert("y".into(), Expr::const_int(10));
    let dt = db.add_transition(
        "dt",
        UniversalTransition::labeled("dt").with_data(TransitionDataSpec::default().with_update(ovf)),
    );
    db.add_input(dp0, dt, 1);
    db.add_output(dt, dp1, 1);
    let mut dstore = DataStoreSpec::new();
    dstore.init_vars.insert("y".into(), DataVal::int(0));
    dstore.domains.insert("y".into(), (0, 5));
    let d_model = db.build_model().with_data_store(dstore);

    let clamp_res = BuiltinHigherOrderBackend::new(
        AnalysisConfig::default(),
        HigherOrderConfig {
            domain_policy: DomainOverflowPolicy::Clamp,
            ..HigherOrderConfig::default()
        },
    )
    .verify(&d_model, &QuerySpec::DeadlockFreedom);
    assert_eq!(clamp_res.verdict, BackendVerdict::Satisfied);
    assert!(clamp_res.degradations.is_exact());

    let unk_res = BuiltinHigherOrderBackend::new(
        AnalysisConfig::default(),
        HigherOrderConfig {
            domain_policy: DomainOverflowPolicy::Unknown,
            ..HigherOrderConfig::default()
        },
    )
    .verify(&d_model, &QuerySpec::DeadlockFreedom);
    assert_eq!(unk_res.verdict, BackendVerdict::Unknown);
    assert_eq!(unk_res.degradations.overall_kind(), ApproximationKind::OverApprox);
}
