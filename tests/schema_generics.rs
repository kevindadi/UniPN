use std::collections::BTreeSet;
use std::convert::Infallible;
use std::mem::size_of;

use serde::{Deserialize, Serialize};
use unipn::analysis::invariants::{FarkasLimits, p_semiflows};
use unipn::analysis::labels::{PlaceLabeling, partition_places, states_where, unfired_labels_in};
use unipn::{
    AnalysisConfig, Arc, ArcDir, BoundedCapacity, CapacityPolicy, CtlFormula,
    ExternalCodec, FairnessAttribution, FnGuard, FnUpdater, GuardPredicate, GuardedSchema,
    IndependenceAmpleSelector, Interval, LabeledSchema, LinearProgram, LinearSolution,
    LinearSolver, LtlFormula, Marking, Net, NetBuilder, NetLike, NetSchema, ObligationSpec, Place,
    PlaceId, PnmlCodec, PorExplorer, PorPreservation, PriorityIndependence, PriorityTimedSchema,
    PtSchema, RomeoCodec, Semantics, State, StateEquationVerdict, StateExplorer, StateUpdater,
    StatefulNet, Transition, TransitionId, TransitionPriority, TransitionTiming,
    UniversalModel, UpperBound, canonical, check_net_state_equation_reachability,
    check_obligations, check_stuttering_refinement, define_net_schema, explore,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
struct Rank(u16);

impl TransitionPriority for Rank {
    type Priority = u16;

    fn priority(&self) -> u16 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct WindowSpec {
    lo: u64,
    hi: u64,
}

impl TransitionTiming<u64> for WindowSpec {
    fn firing_interval(&self) -> Interval<u64> {
        Interval::closed(self.lo, self.hi)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CustomTime(i32);

impl PartialOrd for CustomTime {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for CustomTime {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.cmp(&other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum WorkflowPlace {
    Idle,
    Queued,
    Running,
    Done,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
enum WorkflowAction {
    Enqueue,
    Dispatch,
    Complete,
    Abort,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MinTokensGuard {
    place: PlaceId,
    min: usize,
}

impl GuardPredicate<Marking> for MinTokensGuard {
    type Output = bool;

    fn evaluate(&self, ctx: &Marking) -> bool {
        ctx.tokens(self.place) >= self.min
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BonusTokenUpdater {
    place: PlaceId,
    delta: usize,
}

impl StateUpdater<Marking> for BonusTokenUpdater {
    type Error = Infallible;

    fn apply(&self, ctx: &mut Marking) -> Result<(), Self::Error> {
        let cur = ctx.tokens(self.place);
        ctx.set(self.place, cur + self.delta);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct ExtraCounter {
    steps: u32,
}

struct MaxStepsGuard(u32);

impl GuardPredicate<State<ExtraCounter, usize>> for MaxStepsGuard {
    type Output = bool;

    fn evaluate(&self, ctx: &State<ExtraCounter, usize>) -> bool {
        ctx.extra.steps < self.0
    }
}

struct BumpStepUpdater;

impl StateUpdater<State<ExtraCounter, usize>> for BumpStepUpdater {
    type Error = Infallible;

    fn apply(&self, ctx: &mut State<ExtraCounter, usize>) -> Result<(), Self::Error> {
        ctx.extra.steps += 1;
        Ok(())
    }
}

// Bare marker schema with zero derives.
struct BareMarker;

impl NetSchema for BareMarker {
    type Token = usize;
    type PlaceLabel = String;
    type Capacity = BoundedCapacity;
    type PlaceExt = ();
    type TransitionLabel = ();
    type Priority = i32;
    type Timing = ();
    type Guard = ();
    type Update = ();
    type TransitionExt = ();
    type ArcTiming = ();
    type ArcInscription = ();
    type ArcExt = ();
}

define_net_schema! {
    /// Deliberately reversed and sparse field ordering.
    struct ReversedPtpnSchema {
        Timing = WindowSpec,
        Priority = Rank,
        Capacity = BoundedCapacity,
        PlaceLabel = String,
    }
}

define_net_schema! {
    struct MarkingGuardedSchema {
        Update = Option<BonusTokenUpdater>,
        Guard = Option<MinTokensGuard>,
    }
}

define_net_schema! {
    struct ExtraGuardedSchema {
        Update = BumpStepUpdater,
        Guard = MaxStepsGuard,
    }
}

struct InfeasibleSolver;

impl LinearSolver for InfeasibleSolver {
    fn solve(&self, _lp: &LinearProgram) -> LinearSolution {
        LinearSolution::Infeasible
    }
}

struct TestFairness;

impl FairnessAttribution for TestFairness {
    type Actor = u8;
}

#[test]
fn pt_schema_zst_fields_add_zero_overhead() {
    assert_eq!(
        size_of::<Place<PtSchema>>(),
        size_of::<PlaceId>() + size_of::<String>()
    );
    assert_eq!(
        size_of::<Transition<PtSchema>>(),
        size_of::<TransitionId>() + size_of::<String>()
    );
    let _arc_size = size_of::<Arc<PtSchema>>();
}

#[test]
fn bare_marker_schema_supports_derives_and_serde_without_marker_bounds() {
    let mut net: Net<BareMarker> = Net::new();
    let p0 = net.add_place_with("p0", "Origin".into(), BoundedCapacity::reject(2), ());
    let p1 = net.add_place_with("p1", "Target".into(), BoundedCapacity::clamp(3), ());
    let t0 = net.add_transition_with("t0", (), 5, (), (), (), ());
    net.add_arc(p0, t0, ArcDir::Input, 1);
    net.add_arc(p1, t0, ArcDir::Output, 1);

    let cloned = net.clone();
    assert_eq!(net, cloned);
    assert!(!format!("{net:?}").is_empty());

    #[cfg(feature = "json")]
    {
        let json = serde_json::to_string(&net).unwrap();
        let decoded: Net<BareMarker> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, net);
    }
}

#[test]
fn generic_interval_supports_u64_i64_and_custom_ord() {
    let iu = Interval::closed(1u64, 5u64);
    assert!(iu.is_valid());
    assert!(iu.encloses(Interval::closed(2, 4)));
    assert!(!iu.encloses(Interval::closed(2, 6)));

    let ii = Interval::left_open(-10i64, 0i64);
    assert!(ii.is_valid());
    assert!(!ii.encloses(Interval::closed(-10, 0)));
    assert!(ii.encloses(Interval::closed(-5, 0)));

    let ic = Interval {
        lower: CustomTime(-2),
        lower_open: false,
        upper: UpperBound::Finite {
            value: CustomTime(4),
            open: true,
        },
    };
    assert!(ic.is_valid());
    assert!(ic.encloses(Interval::closed(CustomTime(-2), CustomTime(3))));
    assert!(!ic.encloses(Interval::closed(CustomTime(-2), CustomTime(4))));
}

#[test]
fn custom_ptpn_schema_runs_priority_por_invariants_lp_and_scg() {
    let mut b: NetBuilder<ReversedPtpnSchema> = NetBuilder::new();
    let p_ready = b.add_place_with(
        "ready",
        "Ready".into(),
        BoundedCapacity::unbounded(),
        (),
        1,
    );
    let p_fast = b.add_place_with(
        "fast",
        "Fast".into(),
        BoundedCapacity::new(Some(1), CapacityPolicy::Reject),
        (),
        0,
    );
    let p_slow = b.add_place_with(
        "slow",
        "Slow".into(),
        BoundedCapacity::new(Some(1), CapacityPolicy::Clamp),
        (),
        0,
    );
    let t_fast = b.add_transition_with(
        "t_fast",
        (),
        Rank(10),
        WindowSpec { lo: 1, hi: 2 },
        (),
        (),
        (),
    );
    let t_slow = b.add_transition_with(
        "t_slow",
        (),
        Rank(1),
        WindowSpec { lo: 5, hi: 6 },
        (),
        (),
        (),
    );
    b.add_input(p_ready, t_fast, 1);
    b.add_output(t_fast, p_fast, 1);
    b.add_input(p_ready, t_slow, 1);
    b.add_output(t_slow, p_slow, 1);

    let (net, init, ()) = b.into_parts();

    // PriorityView enforces custom Rank priority ordering.
    let pview = net.with_priority();
    assert_eq!(pview.enabled(&init), vec![t_fast]);
    let prio_graph = explore(&pview, init.clone(), &AnalysisConfig::default());
    assert!(prio_graph.states.iter().any(|m| m.tokens(p_fast) == 1));
    assert!(!prio_graph.states.iter().any(|m| m.tokens(p_slow) == 1));

    // PriorityIndependence + PorExplorer directly over Net<ReversedPtpnSchema>.
    let indep = PriorityIndependence::from_net(&net);
    let por_explorer = PorExplorer::new(
        AnalysisConfig::default(),
        PorPreservation::Safety,
        IndependenceAmpleSelector::new(indep),
    );
    let por_graph = por_explorer.explore(&net, init.clone()).unwrap();
    assert_eq!(por_graph.state_count(), 3);

    // Farkas P-semiflows and LP state-equation pruning on Net<ReversedPtpnSchema>.
    let flows = p_semiflows(&net, FarkasLimits::default()).unwrap();
    assert_eq!(flows.len(), 1);
    assert_eq!(
        check_net_state_equation_reachability(&net, &init, &[(p_fast, 2)], &InfeasibleSolver),
        StateEquationVerdict::ProvenUnreachable
    );

    // Dense-time state-class graph directly on Net<ReversedPtpnSchema>.
    #[cfg(feature = "timed")]
    {
        let scg = unipn::analysis::tpn::state_class_graph(
            &net,
            init.clone(),
            unipn::analysis::tpn::TpnSemantics::default(),
            &AnalysisConfig::default(),
        )
        .unwrap();
        assert!(scg.states.iter().any(|sc| sc.marking.tokens(p_fast) == 1));
        assert!(!scg.states.iter().any(|sc| sc.marking.tokens(p_slow) == 1));
    }

    // Also verify built-in PriorityTimedSchema alias works out of the box.
    let mut std_ptpn: Net<PriorityTimedSchema> = Net::new();
    let sp = std_ptpn.add_place_with("sp", (), BoundedCapacity::reject(2), ());
    let st = std_ptpn.add_transition_with("st", (), 3, Interval::closed(0, 1), (), (), ());
    std_ptpn.add_arc(sp, st, ArcDir::Input, 1);
    assert_eq!(std_ptpn.capacity_of(sp), Some(2));
}

#[test]
fn custom_labeled_schema_runs_label_analyses_obligations_and_refinement() {
    type WfSchema = LabeledSchema<WorkflowPlace, WorkflowAction>;
    let mut b: NetBuilder<WfSchema> = NetBuilder::new();
    let p_idle = b.add_place_with("idle", WorkflowPlace::Idle, (), (), 1);
    let p_queued = b.add_place_with("queued", WorkflowPlace::Queued, (), (), 0);
    let p_run = b.add_place_with("run", WorkflowPlace::Running, (), (), 0);
    let p_done = b.add_place_with("done", WorkflowPlace::Done, (), (), 0);
    let p_fail = b.add_place_with("fail", WorkflowPlace::Failed, (), (), 0);

    let t_enq = b.add_transition_with("enq", WorkflowAction::Enqueue, (), (), (), (), ());
    let t_disp = b.add_transition_with("disp", WorkflowAction::Dispatch, (), (), (), (), ());
    let t_done = b.add_transition_with("done", WorkflowAction::Complete, (), (), (), (), ());
    let t_abort = b.add_transition_with("abort", WorkflowAction::Abort, (), (), (), (), ());

    b.add_input(p_idle, t_enq, 1);
    b.add_output(t_enq, p_queued, 1);
    b.add_input(p_queued, t_disp, 1);
    b.add_output(t_disp, p_run, 1);
    b.add_input(p_run, t_done, 1);
    b.add_output(t_done, p_done, 1);
    b.add_input(p_fail, t_abort, 1);

    let (net, init, ()) = b.into_parts();
    let graph = explore(&net, init, &AnalysisConfig::default());

    let parts = partition_places(&net, canonical);
    assert_eq!(parts.len(), 5);

    let labeling = PlaceLabeling::new(&net, canonical);
    assert_eq!(labeling.labels().len(), 5);
    assert_eq!(labeling.count(&graph.states[0]).get(&WorkflowPlace::Idle), 1);

    let done_states = states_where(&net, &graph, canonical, |c| c.get(&WorkflowPlace::Done) == 1);
    assert_eq!(done_states.len(), 1);

    let unfired = unfired_labels_in(&net, &graph, canonical);
    let unfired_set: BTreeSet<_> = unfired.into_iter().map(|(l, _)| l).collect();
    assert_eq!(unfired_set, BTreeSet::from([WorkflowAction::Abort]));

    let obligations = vec![
        ObligationSpec::Ctl {
            kind: "reachable_done",
            label: "EF done".into(),
            formula: CtlFormula::Ef {
                arg: Box::new(CtlFormula::Atom { atom: "done" }),
            },
        },
        ObligationSpec::Ltl {
            kind: "no_failed",
            label: "G !failed".into(),
            formula: LtlFormula::Always {
                arg: Box::new(LtlFormula::Not {
                    arg: Box::new(LtlFormula::Atom { atom: "failed" }),
                }),
            },
        },
    ];
    let report = check_obligations(
        &graph,
        &obligations,
        |m, a| match *a {
            "done" => m.tokens(p_done) == 1,
            "failed" => m.tokens(p_fail) > 0,
            _ => false,
        },
        |a| (*a).to_string(),
        &TestFairness,
    );
    assert!(report.ok);
    assert_eq!(report.checked, 2);

    let impl_edges: Vec<(usize, usize, Option<WorkflowAction>, usize)> = graph
        .edges
        .iter()
        .enumerate()
        .map(|(idx, &(u, v, t))| (u, v, net.transition(t).map(|tr| tr.label), idx))
        .collect();
    let spec_edges: Vec<(usize, usize, Option<WorkflowAction>)> = impl_edges
        .iter()
        .map(|&(u, v, l, _)| (u, v, l))
        .collect();
    let ref_res = check_stuttering_refinement(
        graph.state_count(),
        0,
        &impl_edges,
        graph.state_count(),
        0,
        &spec_edges,
        |s| graph.states[s].tokens(p_done) == 0,
        |s| graph.states[s].tokens(p_done) == 0,
        |_| false,
        false,
    );
    assert!(ref_res.simulated);
}

#[test]
fn custom_guards_and_updaters_work_on_net_and_stateful_net() {
    // 1. Marking-level GuardPredicate + StateUpdater directly on Net<S>.
    let mut mb: NetBuilder<MarkingGuardedSchema> = NetBuilder::new();
    let p_in = mb.add_place_with_tokens("in", 2);
    let p_gate = mb.add_place_with_tokens("gate", 1);
    let p_out = mb.add_place_with_tokens("out", 0);
    let t = mb.add_transition_with(
        "boost",
        (),
        (),
        (),
        Some(MinTokensGuard {
            place: p_gate,
            min: 2,
        }),
        Some(BonusTokenUpdater {
            place: p_out,
            delta: 3,
        }),
        (),
    );
    mb.add_input(p_in, t, 1);
    mb.add_output(t, p_out, 1);
    let (net, mut m, ()) = mb.into_parts();
    assert!(!net.can_fire(&m, t));
    m.set(p_gate, 2);
    let next = net.fire_enabled(&m, t).unwrap();
    assert_eq!(next.tokens(p_in), 1);
    assert_eq!(next.tokens(p_out), 4);

    // 2. Extra-state GuardPredicate + StateUpdater via StatefulNet.
    let mut eb: NetBuilder<ExtraGuardedSchema> = NetBuilder::new();
    let ep = eb.add_place_with_tokens("ep", 1);
    let et = eb.add_transition_with("loop", (), (), (), MaxStepsGuard(2), BumpStepUpdater, ());
    eb.add_input(ep, et, 1);
    eb.add_output(et, ep, 1);
    let (enet, em0, ()) = eb.into_parts();
    let snet = StatefulNet::new(&enet);
    let g = explore(&snet, State::new(em0, ExtraCounter { steps: 0 }), &AnalysisConfig::default());
    assert_eq!(g.state_count(), 3);
    assert_eq!(g.states.last().unwrap().extra.steps, 2);

    // 3. GuardedSchema with closure-backed FnGuard + FnUpdater.
    let fg = FnGuard(|s: &State<u32, usize>| s.extra < 1);
    let fu = FnUpdater(|s: &mut State<u32, usize>| -> Result<(), Infallible> {
        s.extra += 1;
        Ok(())
    });
    let mut fn_net: Net<GuardedSchema<_, _>> = Net::new();
    let fp = fn_net.add_place_with("fp", (), (), ());
    let ft = fn_net.add_transition_with("ft", (), (), (), fg, fu, ());
    fn_net.add_arc(fp, ft, ArcDir::Input, 1);
    fn_net.add_arc(fp, ft, ArcDir::Output, 1);
    let fn_snet = StatefulNet::new(&fn_net);
    let fg_graph = explore(&fn_snet, State::new(Marking::new(vec![1]), 0u32), &AnalysisConfig::default());
    assert_eq!(fg_graph.state_count(), 2);
}

#[test]
fn lift_from_custom_schema_exports_via_pnml_and_romeo() {
    let mut b: NetBuilder<ReversedPtpnSchema> = NetBuilder::new();
    let p0 = b.add_place_with("p0", "Start".into(), BoundedCapacity::unbounded(), (), 1);
    let p1 = b.add_place_with("p1", "End".into(), BoundedCapacity::reject(4), (), 0);
    let t0 = b.add_transition_with(
        "t0",
        (),
        Rank(5),
        WindowSpec { lo: 1, hi: 3 },
        (),
        (),
        (),
    );
    b.add_input(p0, t0, 1);
    b.add_output(t0, p1, 1);
    let (net, init, ()) = b.into_parts();

    let model = UniversalModel::lift_from(
        &net,
        &init,
        |pl| pl.clone(),
        |_| "step".to_string(),
        |cap| *cap,
        |r| r.0 as i32,
        |w| Some(unipn::TimingSpec::interval(w.firing_interval())),
    );
    assert_eq!(model.validate(), Ok(()));

    let (pnml, _, pnml_deg) = PnmlCodec.export(&model).unwrap();
    assert!(pnml.contains("Start"));
    assert!(!pnml_deg.is_exact());

    let (romeo, _, romeo_deg) = RomeoCodec.export(&model).unwrap();
    assert!(romeo.contains("eft=\"1\""));
    assert!(romeo.contains("lft=\"3\""));
    assert!(
        romeo_deg
            .entries
            .iter()
            .any(|e| e.detail.contains("rejecting place capacities"))
    );
}

#[test]
fn net_structural_prover_and_pinvariant_work_on_custom_schema() {
    use unipn::{NetPInvariantProver, NetStructuralProver, StructuralProperty, StructuralVerdict};

    let mut b: NetBuilder<LabeledSchema<(), ()>> = NetBuilder::new();
    let res = b.add_place_with("res", (), (), (), 1);
    let a0 = b.add_place_with("a0", (), (), (), 1);
    let a1 = b.add_place_with("a1", (), (), (), 0);
    let b0 = b.add_place_with("b0", (), (), (), 1);
    let b1 = b.add_place_with("b1", (), (), (), 0);
    let dead_p = b.add_place_with("dead", (), (), (), 0);

    let ta = b.add_transition("ta");
    b.add_input(a0, ta, 1);
    b.add_input(res, ta, 1);
    b.add_output(ta, a1, 1);
    let ra = b.add_transition("ra");
    b.add_input(a1, ra, 1);
    b.add_output(ra, a0, 1);
    b.add_output(ra, res, 1);

    let tb = b.add_transition("tb");
    b.add_input(b0, tb, 1);
    b.add_input(res, tb, 1);
    b.add_output(tb, b1, 1);
    let rb = b.add_transition("rb");
    b.add_input(b1, rb, 1);
    b.add_output(rb, b0, 1);
    b.add_output(rb, res, 1);

    let (net, init, ()) = b.into_parts();
    let prover = NetPInvariantProver::default();

    assert!(matches!(
        prover.prove_net(&net, &init, &StructuralProperty::MutualExclusion { p1: a1, p2: b1 }),
        StructuralVerdict::Proven { .. }
    ));
    assert!(matches!(
        prover.prove_net(&net, &init, &StructuralProperty::PlaceUnreachable { place: dead_p }),
        StructuralVerdict::Proven { .. }
    ));
    assert!(matches!(
        prover.prove_net(&net, &init, &StructuralProperty::DeadlockFreedom),
        StructuralVerdict::Inconclusive { .. }
    ));

    // Also verifies support for PriorityTimedSchema (Update = (), ArcInscription = ()).
    let mut pb: NetBuilder<PriorityTimedSchema> = NetBuilder::new();
    let pp0 = pb.add_place_with("p0", (), BoundedCapacity::unbounded(), (), 1);
    let pp1 = pb.add_place_with("p1", (), BoundedCapacity::unbounded(), (), 0);
    let p_dead = pb.add_place_with("dead", (), BoundedCapacity::unbounded(), (), 0);
    let pt = pb.add_transition_with("pt", (), 5, Interval::closed(0, 1), (), (), ());
    pb.add_input(pp0, pt, 1);
    pb.add_output(pt, pp1, 1);
    let (pnet, pinit, ()) = pb.into_parts();
    assert!(matches!(
        prover.prove_net(&pnet, &pinit, &StructuralProperty::PlaceUnreachable { place: p_dead }),
        StructuralVerdict::Proven { .. }
    ));
}

#[test]
fn net_reduction_pipeline_and_duplicate_silent_rule_work_on_custom_schema() {
    use unipn::{DuplicateSilentNetTransitionRule, NetReductionPipeline, PreservedSet};

    // 1. Deduplicates identical silent transitions while honoring PreservedSet.
    let mut b: NetBuilder<LabeledSchema<&str, &str>> = NetBuilder::new();
    let p0 = b.add_place_with("p0", "in", (), (), 1);
    let p1 = b.add_place_with("p1", "out", (), (), 0);
    let t0 = b.add_transition_with("t0", "", (), (), (), (), ());
    let t1 = b.add_transition_with("t1", "", (), (), (), (), ());
    let t_obs = b.add_transition_with("t_obs", "visible", (), (), (), (), ());
    for t in [t0, t1, t_obs] {
        b.add_input(p0, t, 1);
        b.add_output(t, p1, 1);
    }
    let (net, init, ()) = b.into_parts();

    let mut pipe = NetReductionPipeline::new();
    pipe.add_rule(Box::new(DuplicateSilentNetTransitionRule));

    let red = net.reduce_with(&init, &pipe, &PreservedSet::new());
    assert_eq!(red.removed_transitions, 1);
    assert_eq!(red.net.num_transitions(), 2);

    let mut kept = PreservedSet::new();
    kept.preserve_transition(t0);
    kept.preserve_transition(t1);
    let red_kept = net.reduce_with(&init, &pipe, &kept);
    assert_eq!(red_kept.removed_transitions, 0);

    // 2. Leaves transitions with non-default priority untouched.
    type OptTimedPrioSchema = PriorityTimedSchema<Option<Interval<u64>>, i32, BoundedCapacity>;
    let mut pb: NetBuilder<OptTimedPrioSchema> = NetBuilder::new();
    let pp0 = pb.add_place_with("p0", (), BoundedCapacity::unbounded(), (), 1);
    let pp1 = pb.add_place_with("p1", (), BoundedCapacity::unbounded(), (), 0);
    let pt0 = pb.add_transition_with("pt0", (), 0, None, (), (), ());
    let pt1 = pb.add_transition_with("pt1", (), 5, None, (), (), ());
    for t in [pt0, pt1] {
        pb.add_input(pp0, t, 1);
        pb.add_output(t, pp1, 1);
    }
    let (pnet, pinit, ()) = pb.into_parts();
    let mut ppipe = NetReductionPipeline::new();
    ppipe.add_rule(Box::new(DuplicateSilentNetTransitionRule));
    let pred = pnet.reduce_with(&pinit, &ppipe, &PreservedSet::new());
    assert_eq!(pred.removed_transitions, 0);
}

#[test]
fn variable_access_and_data_var_independence_work_on_custom_guarded_schema() {
    use std::collections::HashSet;
    use unipn::{
        BoolExpr, CmpOp, DataVarIndependence, Expr, IndependenceRelation,
        StructuralArcIndependence, UnionIndependence, UniversalBuilder, VariableAccess,
    };

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct ReadsVar(Option<u32>);
    impl VariableAccess<u32> for ReadsVar {
        fn read_vars(&self) -> Vec<u32> {
            self.0.into_iter().collect()
        }
    }
    impl GuardPredicate<State<Vec<u32>, usize>> for ReadsVar {
        type Output = bool;
        fn evaluate(&self, ctx: &State<Vec<u32>, usize>) -> bool {
            self.0.is_none_or(|idx| ctx.extra[idx as usize] == 0)
        }
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    struct WritesVar(Option<u32>);
    impl VariableAccess<u32> for WritesVar {
        fn write_vars(&self) -> Vec<u32> {
            self.0.into_iter().collect()
        }
    }
    impl StateUpdater<State<Vec<u32>, usize>> for WritesVar {
        type Error = Infallible;
        fn apply(&self, ctx: &mut State<Vec<u32>, usize>) -> Result<(), Infallible> {
            if let Some(idx) = self.0 {
                ctx.extra[idx as usize] = 1;
            }
            Ok(())
        }
    }

    type VarGuarded = GuardedSchema<ReadsVar, WritesVar>;
    let mut b: NetBuilder<VarGuarded> = NetBuilder::new();
    let p0 = b.add_place_with_tokens("p0", 1);
    let p1 = b.add_place_with_tokens("p1", 0);
    let q0 = b.add_place_with_tokens("q0", 1);
    let q1 = b.add_place_with_tokens("q1", 0);
    let r0 = b.add_place_with_tokens("r0", 1);
    let r1 = b.add_place_with_tokens("r1", 0);

    // t_w0 writes var 0; t_r0 reads var 0 (dependent); t_w1 writes var 1 (independent of both).
    let t_w0 = b.add_transition_with("w0", (), (), (), ReadsVar(None), WritesVar(Some(0)), ());
    let t_r0 = b.add_transition_with("r0", (), (), (), ReadsVar(Some(0)), WritesVar(None), ());
    let t_w1 = b.add_transition_with("w1", (), (), (), ReadsVar(None), WritesVar(Some(1)), ());
    b.add_input(p0, t_w0, 1);
    b.add_output(t_w0, p1, 1);
    b.add_input(q0, t_r0, 1);
    b.add_output(t_r0, q1, 1);
    b.add_input(r0, t_w1, 1);
    b.add_output(t_w1, r1, 1);
    let (net, m0, ()) = b.into_parts();

    let data_indep = DataVarIndependence::<u32>::from_net(&net, HashSet::new());
    let st = State::new(m0, vec![0u32, 0u32]);
    assert!(data_indep.are_dependent(&st, &t_w0, &t_r0));
    assert!(!data_indep.are_dependent(&st, &t_w0, &t_w1));
    assert!(!data_indep.are_dependent(&st, &t_r0, &t_w1));

    let combined = UnionIndependence(
        StructuralArcIndependence::from_net(&net, HashSet::new()),
        data_indep,
    );
    let snet = StatefulNet::new(&net);
    let full = explore(&snet, st.clone(), &AnalysisConfig::default());
    let por = PorExplorer::new(
        AnalysisConfig::default(),
        PorPreservation::Safety,
        IndependenceAmpleSelector::new(combined),
    )
    .explore(&snet, st)
    .unwrap();
    assert!(por.state_count() < full.state_count());

    // `DataVarIndependence::from_model` also extracts variables directly from
    // `BoolExpr` guards and `VarUpdate` RHS expressions even when `ext.reads_vars` is empty.
    let mut ub = UniversalBuilder::new();
    let u0 = ub.add_labeled_place("u0", "u0", 1);
    let u1 = ub.add_labeled_place("u1", "u1", 0);
    let v0 = ub.add_labeled_place("v0", "v0", 1);
    let v1 = ub.add_labeled_place("v1", "v1", 0);
    let tw = ub.add_data_transition(
        "write_x",
        "wx",
        unipn::TransitionDataSpec {
            update: Some([("x".to_string(), Expr::const_int(1))].into_iter().collect()),
            ..Default::default()
        },
    );
    let tr = ub.add_data_transition(
        "read_x",
        "rx",
        unipn::TransitionDataSpec {
            guard: Some(BoolExpr::Cmp {
                op: CmpOp::Eq,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::const_int(1)),
            }),
            ..Default::default()
        },
    );
    ub.add_input(u0, tw, 1);
    ub.add_output(tw, u1, 1);
    ub.add_input(v0, tr, 1);
    ub.add_output(tr, v1, 1);
    let umodel = ub.build_model();
    let uindep = DataVarIndependence::from_model(&umodel, HashSet::new());
    let um0 = umodel.initial_count_marking().unwrap();
    assert!(uindep.are_dependent(&um0, &tw, &tr));
}

#[test]
fn query_spec_deadlock_freedom_outside_works_across_dyn_backends() {
    use unipn::{
        BackendVerdict, BuiltinHigherOrderBackend, BuiltinLpnBackend, HigherOrderConfig,
        PnBackend, QuerySpec, UniversalBuilder,
    };

    // Workflow net: p_start + p_res -> p_work -> p_done + p_res (clean terminal).
    let mut b = UniversalBuilder::new();
    let p_start = b.add_labeled_place("start", "start", 1);
    let p_work = b.add_labeled_place("work", "work", 0);
    let p_done = b.add_labeled_place("done", "done", 0);
    let p_res = b.add_labeled_place("res", "res", 1);
    let t_enter = b.add_labeled_transition("enter", "enter");
    let t_exit = b.add_labeled_transition("exit", "exit");
    b.add_input(p_start, t_enter, 1);
    b.add_input(p_res, t_enter, 1);
    b.add_output(t_enter, p_work, 1);
    b.add_input(p_work, t_exit, 1);
    b.add_output(t_exit, p_done, 1);
    b.add_output(t_exit, p_res, 1);
    let clean_model = b.build_model();

    let allowed: BTreeSet<PlaceId> = [p_done, p_res].into_iter().collect();
    let query = QuerySpec::DeadlockFreedomOutside {
        allowed_places: allowed.clone(),
    };
    let lpn_backend = BuiltinLpnBackend::new(AnalysisConfig::default());
    let ho_backend = BuiltinHigherOrderBackend::new(AnalysisConfig::default(), HigherOrderConfig::default());
    let backends: [&dyn PnBackend; 2] = [&lpn_backend, &ho_backend];

    for backend in backends {
        assert_eq!(
            backend.verify(&clean_model, &QuerySpec::DeadlockFreedom).verdict,
            BackendVerdict::Violated
        );
        assert_eq!(
            backend.verify(&clean_model, &query).verdict,
            BackendVerdict::Satisfied
        );
        let bad_query = QuerySpec::DeadlockFreedomOutside {
            allowed_places: [PlaceId(99)].into_iter().collect(),
        };
        assert_eq!(
            backend.verify(&clean_model, &bad_query).verdict,
            BackendVerdict::Unsupported
        );
    }

    // Deadlocking net: gets stuck in `p_work` (outside `allowed_places`).
    let mut db = UniversalBuilder::new();
    let ds = db.add_labeled_place("start", "start", 1);
    let dw = db.add_labeled_place("work", "work", 0);
    let dd = db.add_labeled_place("done", "done", 0);
    let te = db.add_labeled_transition("enter", "enter");
    db.add_input(ds, te, 1);
    db.add_output(te, dw, 1);
    let stuck_model = db.build_model();
    let stuck_q = QuerySpec::DeadlockFreedomOutside {
        allowed_places: [dd].into_iter().collect(),
    };
    for backend in backends {
        let res = backend.verify(&stuck_model, &stuck_q);
        assert_eq!(res.verdict, BackendVerdict::Violated);
        assert_eq!(res.witness.len(), 1);
        let empty_q = QuerySpec::DeadlockFreedomOutside {
            allowed_places: BTreeSet::new(),
        };
        assert_eq!(
            backend.verify(&stuck_model, &empty_q).verdict,
            BackendVerdict::Violated
        );
    }

    // Draining net: blocked empty marking has no tokens outside allowed_places,
    // so DeadlockFreedomOutside({}) returns Satisfied while DeadlockFreedom returns Violated.
    let mut eb = UniversalBuilder::new();
    let ep0 = eb.add_labeled_place("p0", "p0", 1);
    let et0 = eb.add_labeled_transition("drain", "drain");
    eb.add_input(ep0, et0, 1);
    let draining_model = eb.build_model();
    let empty_q = QuerySpec::DeadlockFreedomOutside {
        allowed_places: BTreeSet::new(),
    };
    for backend in backends {
        assert_eq!(
            backend.verify(&draining_model, &QuerySpec::DeadlockFreedom).verdict,
            BackendVerdict::Violated
        );
        assert_eq!(
            backend.verify(&draining_model, &empty_q).verdict,
            BackendVerdict::Satisfied
        );
    }

    #[cfg(feature = "json")]
    {
        let encoded = serde_json::to_string(&query).unwrap();
        let decoded: QuerySpec = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, query);
    }
}

#[test]
fn lift_to_universal_preserves_guards_updates_metadata_and_data_store() {
    use unipn::{
        BoolExpr, CmpOp, DataStoreSpec, DataVal, Expr, LiftToUniversal, ProfileFlag,
        UniversalPlaceExt, UniversalTransitionExt, VarUpdate,
    };

    struct CustomLifter;
    impl LiftToUniversal<GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>>
        for CustomLifter
    {
        type PlaceLabel = String;
        type TransitionLabel = String;
        type PlaceExt = ();
        type TransitionExt = ();
        type ArcExt = ();

        fn place_label(
            &self,
            place: &Place<GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>>,
        ) -> String {
            place.label.clone()
        }

        fn transition_label(
            &self,
            transition: &Transition<
                GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>,
            >,
        ) -> String {
            transition.label.clone()
        }

        fn place_capacity(
            &self,
            place: &Place<GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>>,
        ) -> BoundedCapacity {
            place.capacity
        }

        fn place_ext(
            &self,
            place: &Place<GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>>,
        ) -> UniversalPlaceExt {
            let mut ext = UniversalPlaceExt::default();
            ext.metadata.insert("origin".into(), place.name.clone());
            ext
        }

        fn transition_guard(
            &self,
            transition: &Transition<
                GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>,
            >,
        ) -> Option<BoolExpr> {
            Some(transition.guard.clone())
        }

        fn transition_update(
            &self,
            transition: &Transition<
                GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>,
            >,
        ) -> Option<VarUpdate> {
            (!transition.update.is_empty()).then(|| transition.update.clone())
        }

        fn transition_ext(
            &self,
            transition: &Transition<
                GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>,
            >,
        ) -> UniversalTransitionExt {
            let mut ext = UniversalTransitionExt::default();
            ext.metadata.insert("kind".into(), transition.label.clone());
            ext
        }

        fn data_store(&self) -> DataStoreSpec {
            let mut store = DataStoreSpec::new();
            store.init_vars.insert("flag".into(), DataVal::int(0));
            store
        }
    }

    type MySchema = GuardedSchema<BoolExpr, VarUpdate, String, String, BoundedCapacity>;
    let mut b: NetBuilder<MySchema> = NetBuilder::new();
    let p0 = b.add_place_with("p0", "ready".into(), BoundedCapacity::reject(1), (), 1);
    let p1 = b.add_place_with("p1", "done".into(), BoundedCapacity::reject(1), (), 0);
    let guard = BoolExpr::Cmp {
        op: CmpOp::Eq,
        lhs: Box::new(Expr::var("flag")),
        rhs: Box::new(Expr::const_int(0)),
    };
    let update: VarUpdate = [("flag".into(), Expr::const_int(1))].into_iter().collect();
    let t0 = b.add_transition_with(
        "step",
        "fire".into(),
        (),
        (),
        guard.clone(),
        update.clone(),
        (),
    );
    b.add_input(p0, t0, 1);
    b.add_output(t0, p1, 1);
    let (net, init, ()) = b.into_parts();

    let model = UniversalModel::lift_with(&net, &init, &CustomLifter);
    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Data));
    assert_eq!(model.net.places[0].ext.metadata.get("origin").map(String::as_str), Some("p0"));
    assert_eq!(model.net.transitions[0].guard, Some(guard));
    assert_eq!(model.net.transitions[0].update, Some(update));
    assert_eq!(model.net.transitions[0].ext.metadata.get("kind").map(String::as_str), Some("fire"));
    assert_eq!(model.data_store.init_vars.get("flag"), Some(&DataVal::int(0)));

    // Mismatched initial marking length is preserved so validate() reports MarkingLengthMismatch.
    let short_init = Marking::new(vec![1usize]);
    let mismatched = UniversalModel::lift_with(&net, &short_init, &CustomLifter);
    assert_eq!(
        mismatched.validate(),
        Err(unipn::ValidationError::MarkingLengthMismatch {
            expected: 2,
            actual: 1,
        })
    );
}
