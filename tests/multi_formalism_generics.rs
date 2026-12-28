use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use unipn::{
    AnalysisConfig, ArcDataSpec, BackendVerdict, BoundAction, BuiltinExplorer,
    BuiltinHigherOrderBackend, BuiltinLpnBackend, BuiltinPastLtlChecker, CapacityClampEvent,
    CapacityPolicy, ColorSort, ControlSub, CountMarkingMut, CountMarkingView, DataStoreSpec,
    DataVal, DataVarIndependence, DomainOverflowPolicy, DuplicateSilentTransitionRule,
    ExecutionMode, Expr, ExternalCodec, FairnessConstraint, FairnessExpr, FiredMode,
    FnStepAtomEvaluator, FnStopCondition, GenericUniversalBuilder, HigherOrderConfig,
    HigherOrderNetView, HigherOrderState, IndependenceAmpleSelector, IndependenceRelation,
    InputArcTerm, LinearProgram, LinearSolution, LinearSolver, LolaCodec, LtlFormula, Marking,
    NodeLabel, ObservableTransitionSystem, PInvariantProver, PastLtlChecker, PastLtlFormula,
    PlaceId, PlaceRoleTag, PnBackend, PnmlCodec, PorExplorer, PorPreservation, PreservedSet,
    PriorityIndependence, QuerySpec, ReductionPipeline, StateEquationVerdict, StateExplorer,
    StateGraph, StepDiagnostic, StructuralArcIndependence, StructuralProperty, StructuralProver,
    StructuralVerdict, TinaCodec, TokenAlgebra, TokenBag, TokenInit, TokenOutputTerm, TokenStore,
    TransitionDataSpec, UnionIndependence, UniversalBuilder, UniversalPlace, UniversalTransition,
    Val, VarUpdate, check_ltl_graph, check_state_equation_reachability, compute_sccs_in,
    explore_ts_with_stop,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CustomPlaceLabel {
    tag: String,
    kind: u8,
}

impl NodeLabel for CustomPlaceLabel {
    fn is_silent(&self) -> bool {
        self.tag.is_empty()
    }

    fn display_label(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.tag)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CustomTransLabel {
    op: String,
}

impl NodeLabel for CustomTransLabel {
    fn is_silent(&self) -> bool {
        self.op.is_empty()
    }

    fn display_label(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.op)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BitMarking(u64, usize);

impl CountMarkingView for BitMarking {
    fn num_places(&self) -> usize {
        self.1
    }

    fn tokens_opt(&self, place: PlaceId) -> Option<usize> {
        (place.index() < self.1).then(|| ((self.0 >> place.index()) & 1) as usize)
    }
}

impl CountMarkingMut for BitMarking {
    fn set_tokens(&mut self, place: PlaceId, count: usize) -> bool {
        if place.index() >= self.1 {
            return false;
        }
        if count > 0 {
            self.0 |= 1u64 << place.index();
        } else {
            self.0 &= !(1u64 << place.index());
        }
        true
    }
}

#[test]
fn marking_views_token_algebra_and_symbolic_semiflow_sum() {
    // 1. TokenAlgebra on usize and TokenBag
    assert_eq!(usize::empty(), 0);
    assert!(2usize.is_covered_by(&5));
    assert_eq!(2usize.checked_add_tokens(&3), Some(5));
    assert_eq!(5usize.checked_sub_tokens(&3), Some(2));
    assert_eq!(3usize.saturating_add_capped(&4, Some(5)), (5, true));
    assert_eq!(2usize.saturating_add_capped(&2, Some(5)), (4, false));

    let mut b1 = TokenBag::new();
    b1.insert(DataVal::int(1), 2);
    let mut b2 = TokenBag::new();
    b2.insert(DataVal::int(2), 3);
    let (merged, overflowed) = b1.saturating_add_capped(&b2, Some(4));
    assert!(overflowed);
    assert_eq!(merged.total_count(), 4);
    assert!(TokenBag::singleton(DataVal::int(1)).is_covered_by(&b1));
    assert_eq!(
        b1.checked_sub_tokens(&TokenBag::singleton(DataVal::int(1)))
            .unwrap()
            .total_count(),
        1
    );

    // 2. CountMarkingView & CountMarkingMut on custom bit-packed marking
    let mut b = UniversalBuilder::new();
    let p_ctrl = b.add_marked_place(
        "ctrl",
        UniversalPlace::labeled("c").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let p_end = b.add_marked_place(
        "end",
        UniversalPlace::labeled("e").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let m = b.build_model();

    let mut bm = BitMarking(0, 2);
    bm.set_tokens(p_ctrl, 1);
    assert!(m.net.is_deadlock_view(&bm));
    bm.set_tokens(p_ctrl, 0);
    bm.set_tokens(p_end, 1);
    assert!(!m.net.is_deadlock_view(&bm));

    // TokenStore trait works on Marking<TokenInit>
    assert_eq!(m.initial.len(), 2);
    assert_eq!(m.initial.get_slot(p_ctrl), Some(&TokenInit::Count(1)));

    // 3. HigherOrderState implements CountMarkingView
    let ho_state = HigherOrderState::from_model(&m).unwrap();
    assert_eq!(ho_state.tokens_opt(p_ctrl), Some(1));
    assert!(!ho_state.is_empty_at(p_ctrl));
    assert!(ho_state.is_empty_at(p_end));

    // 4. Symbolic P-semiflow sum preserves symbolic parameter expressions
    let mut sb = UniversalBuilder::new();
    let sp0 = sb.add_symbolic_place("p0", UniversalPlace::labeled("p0"), Expr::param("N"));
    let sp1 = sb.add_marked_place("p1", UniversalPlace::labeled("p1"), 2);
    let st = sb.add_labeled_transition("t", "move");
    sb.add_input(sp0, st, 1);
    sb.add_output(st, sp1, 1);
    let sm = sb.build_model();
    let flows = unipn::analysis::invariants::p_semiflows(&sm.net, Default::default()).unwrap();
    assert_eq!(flows.len(), 1);
    let sym_sum = flows[0].weighted_sum_symbolic(&sm.initial);
    let mut params = BTreeMap::new();
    params.insert("N".to_string(), Val::int(5));
    assert_eq!(unipn::eval_expr_with_params(&sym_sum, &BTreeMap::new(), &params), Val::int(7));
}

#[test]
fn observable_transition_system_captures_clamp_and_higher_order_events() {
    // 1. CapacityClampEvent on UniversalNet
    let mut b = UniversalBuilder::new();
    let p0 = b.add_bounded_place("p0", "p0", 1, 1, CapacityPolicy::Clamp);
    let p1 = b.add_bounded_place("p1", "p1", 1, 1, CapacityPolicy::Clamp);
    let t = b.add_labeled_transition("t", "produce");
    b.add_input(p0, t, 1);
    b.add_output(t, p1, 1);
    let m = b.build_model();

    let mut events: Vec<CapacityClampEvent> = Vec::new();
    let init = m.initial_count_marking().unwrap();
    let next = m.net.fire_observed(&init, &t, &mut events).unwrap();
    assert_eq!(next.tokens(p1), 1);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].place, p1);
    assert_eq!(events[0].pre_tokens, 1);
    assert_eq!(events[0].added, 1);
    assert_eq!(events[0].capacity, 1);

    // 2. StepDiagnostic on HigherOrderNetView (DomainWidened + CapacityClamp)
    let mut hb = UniversalBuilder::new();
    let hp0 = hb.add_bounded_place("hp0", "hp0", 1, 1, CapacityPolicy::Clamp);
    let hp1 = hb.add_bounded_place("hp1", "hp1", 1, 1, CapacityPolicy::Clamp);
    let mut upd = VarUpdate::new();
    upd.insert("x".into(), Expr::const_int(99));
    let ht = hb.add_transition(
        "ht",
        UniversalTransition::labeled("bump").with_data(TransitionDataSpec {
            guard: None,
            guard_expr: None,
            update: Some(upd),
            reads_vars: Vec::new(),
            writes_vars: vec!["x".into()],
        }),
    );
    hb.add_input(hp0, ht, 1);
    hb.add_output(ht, hp1, 1);
    let mut ds = DataStoreSpec::new();
    ds.init_vars.insert("x".into(), DataVal::int(0));
    ds.domains.insert("x".into(), (0, 5));
    let hm = hb.build_model().with_data_store(ds);
    let view = HigherOrderNetView::new(
        &hm,
        HigherOrderConfig {
            domain_policy: DomainOverflowPolicy::Unknown,
            ..Default::default()
        },
    )
    .unwrap();
    let hinit = HigherOrderState::from_model(&hm).unwrap();
    let mut diags: Vec<StepDiagnostic> = Vec::new();
    let _ = view
        .fire_observed(&hinit, &FiredMode::plain(ht), &mut diags)
        .unwrap();
    assert!(diags.iter().any(|d| matches!(d, StepDiagnostic::CapacityClamp(_))));
    assert!(
        diags
            .iter()
            .any(|d| matches!(d, StepDiagnostic::DomainWidened { var, .. } if var == "x"))
    );
}

#[test]
fn generic_labels_codecs_backends_and_execution_mode_dispatch() {
    let mut b = GenericUniversalBuilder::<CustomPlaceLabel, CustomTransLabel>::new();
    let p0 = b.add_marked_place(
        "p0",
        UniversalPlace::with_label(CustomPlaceLabel {
            tag: "ready".into(),
            kind: 1,
        })
        .with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let p1 = b.add_marked_place(
        "p1",
        UniversalPlace::with_label(CustomPlaceLabel {
            tag: "done".into(),
            kind: 2,
        })
        .with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t = b.add_transition(
        "step",
        UniversalTransition::with_label(CustomTransLabel { op: "run".into() }),
    );
    b.add_input(p0, t, 1);
    b.add_output(t, p1, 1);
    let model = b.build_model();

    assert_eq!(model.recommended_execution_mode(), ExecutionMode::DiscreteLpn);

    // Zero-copy PnBackend::verify_labeled on both built-in backends.
    let lpn_res = BuiltinLpnBackend::default().verify_labeled(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(lpn_res.verdict, BackendVerdict::Satisfied);
    let ho_res =
        BuiltinHigherOrderBackend::default().verify_labeled(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(ho_res.verdict, BackendVerdict::Satisfied);

    // Extended QuerySpec variants return Unsupported cleanly on LPN backend.
    assert_eq!(
        BuiltinLpnBackend::default()
            .verify_labeled(&model, &QuerySpec::SteadyState { place: p0 })
            .verdict,
        BackendVerdict::Unsupported
    );

    // ExternalCodec::export_labeled works across PNML/Tina/LoLA.
    assert!(PnmlCodec.export_labeled(&model).is_ok());
    assert!(TinaCodec.export_labeled(&model).is_ok());
    assert!(LolaCodec.export_labeled(&model).is_ok());

    // JsonCodec typed round-trip preserves custom PL/TL structs losslessly.
    #[cfg(feature = "json")]
    {
        let (json_text, _, deg) = unipn::JsonCodec.export_typed(&model).unwrap();
        assert!(deg.is_exact());
        let (decoded, _, _) = unipn::JsonCodec
            .import_typed::<CustomPlaceLabel, CustomTransLabel>(&json_text)
            .unwrap();
        assert_eq!(decoded.net.places[0].kind.label.kind, 1);
        assert_eq!(decoded.net.transitions[0].kind.label.op, "run");
    }

    // Pluggable explorer dispatch helpers.
    let g = model
        .explore_lpn_with(&BuiltinExplorer::new(AnalysisConfig::default()))
        .unwrap();
    assert_eq!(g.state_count(), 2);
    let hg = model
        .explore_higher_order_with(
            HigherOrderConfig::default(),
            &BuiltinExplorer::new(AnalysisConfig::default()),
        )
        .unwrap()
        .unwrap();
    assert_eq!(hg.state_count(), 2);
    let mode = FiredMode::new(t, BTreeMap::from([("k".into(), DataVal::int(7))]));
    assert_eq!(
        mode.action_binding().and_then(|m| m.get("k")),
        Some(&DataVal::int(7))
    );
}

#[test]
fn state_graph_truncated_frontier_stop_condition_and_scc_condensation() {
    // Reversible 2-state cycle s0 <-> s1.
    let mut b = UniversalBuilder::new();
    let p0 = b.add_labeled_place("p0", "p0", 1);
    let p1 = b.add_labeled_place("p1", "p1", 0);
    let t0 = b.add_labeled_transition("t0", "a");
    let t1 = b.add_labeled_transition("t1", "b");
    b.add_input(p0, t0, 1);
    b.add_output(t0, p1, 1);
    b.add_input(p1, t1, 1);
    b.add_output(t1, p0, 1);
    let m = b.build_model();

    let init = m.initial_count_marking().unwrap();
    let full = BuiltinExplorer::new(AnalysisConfig::default())
        .explore(&m.net, init.clone())
        .unwrap();
    let scc = compute_sccs_in(&full);
    assert!(scc.is_reversible);
    assert!(scc.has_home_state);
    assert_eq!(scc.nontrivial_bsccs.len(), 1);
    assert!(full.truncated_states().is_empty());

    // Early stopping via StopCondition marks truncated and populates frontier.
    let stopped = explore_ts_with_stop(
        &m.net,
        init,
        &AnalysisConfig::default(),
        &FnStopCondition(|_: &Marking, idx: usize, _: bool| idx == 0),
    );
    assert!(stopped.is_truncated());
    assert!(!stopped.truncated_states().is_empty());
    let scc_stopped = compute_sccs_in(&stopped);
    assert!(!scc_stopped.is_reversible);
}

#[test]
fn polymorphic_por_independence_and_profile_aware_reduction_pipeline() {
    // Two independent silent transitions + a duplicate silent transition.
    let mut b = UniversalBuilder::new();
    let p_a0 = b.add_labeled_place("a0", "a0", 1);
    let p_a1 = b.add_labeled_place("a1", "a1", 0);
    let p_b0 = b.add_labeled_place("b0", "b0", 1);
    let p_b1 = b.add_labeled_place("b1", "b1", 0);
    let ta1 = b.add_labeled_transition("ta1", "");
    let ta2 = b.add_labeled_transition("ta2", "");
    let tb = b.add_labeled_transition("tb", "");
    b.add_input(p_a0, ta1, 1);
    b.add_output(ta1, p_a1, 1);
    b.add_input(p_a0, ta2, 1);
    b.add_output(ta2, p_a1, 1);
    b.add_input(p_b0, tb, 1);
    b.add_output(tb, p_b1, 1);
    let model = b.build_model();

    // 1. ReductionPipeline eliminates duplicate silent transition ta2.
    let mut pipe = ReductionPipeline::new();
    pipe.add_rule(Box::new(DuplicateSilentTransitionRule));
    let red = model.reduce_model_with(&pipe, &PreservedSet::new());
    assert_eq!(red.removed_transitions, 1);
    assert_eq!(red.model.net.num_transitions(), 2);

    // 2. PorExplorer with StructuralArcIndependence reduces interleavings while keeping final deadlock.
    let ind = UnionIndependence(
        StructuralArcIndependence::from_net(&red.model.net, HashSet::new()),
        UnionIndependence(
            DataVarIndependence::from_model(&red.model, HashSet::new()),
            PriorityIndependence::from_model(&red.model),
        ),
    );
    let full = BuiltinExplorer::new(AnalysisConfig::default())
        .explore(&red.model.net, red.model.initial_count_marking().unwrap())
        .unwrap();
    let por = PorExplorer::new(
        AnalysisConfig::default(),
        PorPreservation::Branching,
        IndependenceAmpleSelector::new(ind),
    )
    .explore(&red.model.net, red.model.initial_count_marking().unwrap())
    .unwrap();
    assert!(por.state_count() < full.state_count());
    assert_eq!(por.blocked_states().len(), full.blocked_states().len());

    // Ensure UnionIndependence trait object is sound on DataVar conflict.
    let mut db = UniversalBuilder::new();
    let dp0 = db.add_labeled_place("dp0", "dp0", 1);
    let dt0 = db.add_transition(
        "dt0",
        UniversalTransition::labeled("w1").with_data(TransitionDataSpec {
            writes_vars: vec!["shared".into()],
            ..Default::default()
        }),
    );
    let dt1 = db.add_transition(
        "dt1",
        UniversalTransition::labeled("r1").with_data(TransitionDataSpec {
            reads_vars: vec!["shared".into()],
            ..Default::default()
        }),
    );
    db.add_input(dp0, dt0, 1);
    db.add_input(dp0, dt1, 1);
    let dm = db.build_model();
    let dv = DataVarIndependence::from_model(&dm, HashSet::new());
    let dinit = dm.initial_count_marking().unwrap();
    assert!(dv.are_dependent(&dinit, &dt0, &dt1));
    // Profile-aware rule skips DPN models safely.
    let d_red = dm.reduce_model_with(&pipe, &PreservedSet::new());
    assert_eq!(d_red.removed_transitions, 0);
}

#[test]
fn compound_fairness_action_atom_evaluator_and_past_ltl_checker() {
    // s0 -> s1 (via t0) -> s0 (via t1)
    let edges = vec![(0, 1, 0), (1, 0, 1)];
    let fair = vec![FairnessConstraint::JusticeExpr {
        expr: FairnessExpr::And {
            args: vec![
                FairnessExpr::Atom { atom: "at1" },
                FairnessExpr::Not {
                    arg: Box::new(FairnessExpr::Atom { atom: "never" }),
                },
            ],
        },
    }];
    let ltl = LtlFormula::Always {
        arg: Box::new(LtlFormula::Eventually {
            arg: Box::new(LtlFormula::Atom { atom: "at1" }),
        }),
    };
    let res = check_ltl_graph(
        2,
        0,
        &edges,
        &ltl,
        &fair,
        |s, a| match *a {
            "at1" => s == 1,
            _ => false,
        },
        |a| (*a).to_string(),
    );
    assert!(res.satisfied);

    // BuiltinPastLtlChecker over a graph with non-ActionTransition actions!
    #[derive(Clone)]
    struct SimpleGraph;
    impl StateGraph for SimpleGraph {
        type State = usize;
        type Action = &'static str;

        fn state_count(&self) -> usize {
            3
        }
        fn edge_count(&self) -> usize {
            2
        }
        fn initial_state(&self) -> usize {
            0
        }
        fn state(&self, index: usize) -> Option<&usize> {
            match index {
                0 => Some(&0),
                1 => Some(&1),
                2 => Some(&2),
                _ => None,
            }
        }
        fn for_each_out_edge(&self, state: usize, mut f: impl FnMut(usize, &'static str)) {
            match state {
                0 => f(1, "lock"),
                1 => f(2, "unlock"),
                _ => {}
            }
        }
        fn blocked_states(&self) -> &[usize] {
            &[2]
        }
        fn is_truncated(&self) -> bool {
            false
        }
        fn trace_to(&self, target: usize) -> Vec<&'static str> {
            match target {
                1 => vec!["lock"],
                2 => vec!["lock", "unlock"],
                _ => vec![],
            }
        }
    }

    let eval = FnStepAtomEvaluator::new(
        |_s, _a: &&'static str| false,
        |_from, act: &&'static str, _to, atom: &&'static str| act == atom,
        |a: &&'static str| (*a).to_string(),
    );
    let ok_spec = PastLtlFormula::Implies {
        lhs: Box::new(PastLtlFormula::Atom { atom: "unlock" }),
        rhs: Box::new(PastLtlFormula::Once {
            arg: Box::new(PastLtlFormula::Atom { atom: "lock" }),
        }),
    };
    assert!(
        BuiltinPastLtlChecker
            .check_globally_past(&SimpleGraph, &ok_spec, &eval)
            .unwrap()
            .satisfied
    );
    let bad_spec = PastLtlFormula::Implies {
        lhs: Box::new(PastLtlFormula::Atom { atom: "unlock" }),
        rhs: Box::new(PastLtlFormula::Once {
            arg: Box::new(PastLtlFormula::Atom { atom: "never" }),
        }),
    };
    let bad = BuiltinPastLtlChecker
        .check_globally_past(&SimpleGraph, &bad_spec, &eval)
        .unwrap();
    assert!(!bad.satisfied);
    assert!(bad.trace.is_some());
}

#[test]
fn linear_solver_trait_and_p_invariant_prover_work_across_profiles() {
    struct AlwaysInfeasibleSolver;
    impl LinearSolver for AlwaysInfeasibleSolver {
        fn solve(&self, _lp: &LinearProgram) -> LinearSolution {
            LinearSolution::Infeasible
        }
    }

    let mut b = UniversalBuilder::new();
    let p_free = b.add_labeled_place("free", "free", 1);
    let p_h1 = b.add_labeled_place("h1", "h1", 0);
    let p_h2 = b.add_labeled_place("h2", "h2", 0);
    let t1_in = b.add_labeled_transition("t1_in", "lock1");
    let t1_out = b.add_labeled_transition("t1_out", "unlock1");
    let t2_in = b.add_labeled_transition("t2_in", "lock2");
    let t2_out = b.add_labeled_transition("t2_out", "unlock2");
    b.add_input(p_free, t1_in, 1);
    b.add_output(t1_in, p_h1, 1);
    b.add_input(p_h1, t1_out, 1);
    b.add_output(t1_out, p_free, 1);
    b.add_input(p_free, t2_in, 1);
    b.add_output(t2_in, p_h2, 1);
    b.add_input(p_h2, t2_out, 1);
    b.add_output(t2_out, p_free, 1);
    let model = b.build_model();

    let prover = PInvariantProver::default();
    assert!(matches!(
        prover.prove(
            &model,
            &StructuralProperty::MutualExclusion { p1: p_h1, p2: p_h2 }
        ),
        StructuralVerdict::Proven { .. }
    ));
    assert_eq!(
        check_state_equation_reachability(&model, &[(p_h1, 1), (p_h2, 1)], &AlwaysInfeasibleSolver),
        StateEquationVerdict::ProvenUnreachable
    );

    // Non-uniform colored arc expression skips linear state equation soundly.
    let mut cb = UniversalBuilder::new();
    let cp0 = cb.add_colored_place("cp0", "cp0", 1, ColorSort::Int { domain: None });
    let cp1 = cb.add_colored_place("cp1", "cp1", 0, ColorSort::Int { domain: None });
    let ct = cb.add_labeled_transition("ct", "move");
    cb.add_arc(
        cp0,
        ct,
        unipn::ArcDir::Input,
        1,
        unipn::UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("x")],
            ..Default::default()
        }),
    );
    cb.add_arc(
        cp1,
        ct,
        unipn::ArcDir::Output,
        1,
        unipn::UniversalArc::default().with_data(ArcDataSpec {
            output_terms: vec![TokenOutputTerm::single(Expr::var("x"))],
            ..Default::default()
        }),
    );
    let cmodel = cb.build_model();
    assert!(matches!(
        check_state_equation_reachability(&cmodel, &[(cp1, 1)], &AlwaysInfeasibleSolver),
        StateEquationVerdict::SkippedUnsupportedProfile { .. }
    ));
}

#[cfg(feature = "timed")]
#[test]
fn timed_state_class_and_higher_order_explorer_dispatch() {
    use unipn::analysis::tpn::{NewlyEnabled, TpnSemantics};
    use unipn::{Interval, TimingSpec, state_class_graph_with, timed_higher_order_graph_with};

    let mut b = UniversalBuilder::new();
    let p0 = b.add_labeled_place("p0", "p0", 1);
    let p1 = b.add_labeled_place("p1", "p1", 0);
    let t = b.add_timed_transition("t", "tick", TimingSpec::interval(Interval::closed(1, 2)));
    b.add_input(p0, t, 1);
    b.add_output(t, p1, 1);
    let model = b.build_model();
    assert_eq!(model.recommended_execution_mode(), ExecutionMode::TimedLpn);

    let scg = state_class_graph_with(
        &model.net,
        model.initial_count_marking().unwrap(),
        TpnSemantics::default(),
        &BuiltinExplorer::new(AnalysisConfig::default()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(scg.state_count(), 2);
    assert!(scg.state(0).unwrap().tokens_opt(p0) == Some(1));

    let thog = timed_higher_order_graph_with(
        &model,
        HigherOrderConfig::default(),
        NewlyEnabled::Atomic,
        &BuiltinExplorer::new(AnalysisConfig::default()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(thog.state_count(), 2);
    assert!(thog.state(0).unwrap().tokens_opt(p0) == Some(1));

    // Timed model is skipped safely by LPN-only DuplicateSilentTransitionRule.
    let mut pipe = ReductionPipeline::new();
    pipe.add_rule(Box::new(DuplicateSilentTransitionRule));
    let red = model.reduce_model_with(&pipe, &PreservedSet::new());
    assert_eq!(red.removed_transitions, 0);
}
