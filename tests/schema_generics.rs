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
