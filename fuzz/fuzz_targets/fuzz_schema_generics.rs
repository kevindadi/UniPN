#![no_main]

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::convert::Infallible;

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use unipn::analysis::invariants::FarkasLimits;
use unipn::analysis::labels::{PlaceLabeling, partition_places, states_where, unfired_labels_in};
use unipn::analysis::tpn::{TpnSemantics, state_class_graph};
use unipn::{
    AnalysisConfig, ArcDir, BoolExpr, BoundedCapacity, CapacityClampEvent, CapacityPolicy, CmpOp,
    CtlFormula, DataStoreSpec, DataVal, DataVarIndependence, DuplicateSilentNetTransitionRule,
    Expr, ExternalCodec, GuardPredicate, GuardedSchema, IndependenceAmpleSelector, Interval,
    LabeledSchema, LiftToUniversal, LinearProgram, LinearSolution, LinearSolver, LtlFormula,
    Marking, NetBuilder, NetLike, NetPInvariantProver, NetReductionPipeline, NetStructuralProver,
    NoFairnessAttribution, NodeLabel, ObligationSpec, ObservableTransitionSystem, Place, PlaceId,
    PorExplorer, PorPreservation, PreservedSet, PriorityIndependence, RomeoCodec, State,
    StateExplorer, StateUpdater, StatefulNet, StructuralArcIndependence, StructuralProperty,
    StructuralVerdict, TimingSpec, Transition, TransitionPriority, TransitionTiming, UnionIndependence,
    UniversalModel, UniversalPlaceExt, UniversalTransitionExt, VarUpdate, VariableAccess,
    canonical, check_net_state_equation_reachability, check_obligations,
    check_stuttering_refinement, define_net_schema, explore,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct FuzzWindow {
    lo: u8,
    span: u8,
}

impl TransitionTiming<u64> for FuzzWindow {
    fn firing_interval(&self) -> Interval<u64> {
        let lo = (self.lo % 5) as u64;
        let hi = lo + (self.span % 4) as u64;
        Interval::closed(lo, hi)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct FuzzRank(i16);

impl TransitionPriority for FuzzRank {
    type Priority = i16;

    fn priority(&self) -> i16 {
        self.0
    }
}

define_net_schema! {
    struct FuzzPtpnSchema {
        Capacity = BoundedCapacity,
        Priority = FuzzRank,
        Timing = FuzzWindow,
    }
}

struct StubSolver;

impl LinearSolver for StubSolver {
    fn solve(&self, _lp: &LinearProgram) -> LinearSolution {
        LinearSolution::Infeasible
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FuzzGuard {
    var: Option<u8>,
    ge: i8,
}

impl VariableAccess<u8> for FuzzGuard {
    fn read_vars(&self) -> Vec<u8> {
        self.var.map(|v| v % 2).into_iter().collect()
    }
}

impl GuardPredicate<State<[i8; 2], usize>> for FuzzGuard {
    type Output = bool;

    fn evaluate(&self, ctx: &State<[i8; 2], usize>) -> bool {
        match self.var {
            Some(v) => ctx.extra[(v % 2) as usize] >= self.ge,
            None => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FuzzUpdater {
    var: Option<u8>,
    delta: i8,
}

impl VariableAccess<u8> for FuzzUpdater {
    fn write_vars(&self) -> Vec<u8> {
        self.var.map(|v| v % 2).into_iter().collect()
    }
}

impl StateUpdater<State<[i8; 2], usize>> for FuzzUpdater {
    type Error = Infallible;

    fn apply(&self, ctx: &mut State<[i8; 2], usize>) -> Result<(), Infallible> {
        if let Some(v) = self.var {
            let slot = &mut ctx.extra[(v % 2) as usize];
            *slot = slot.saturating_add(self.delta).clamp(-2, 2);
        }
        Ok(())
    }
}

type FuzzGuardedSchema = GuardedSchema<FuzzGuard, FuzzUpdater, String, String, BoundedCapacity>;

struct FuzzGuardedLifter;

impl LiftToUniversal<FuzzGuardedSchema> for FuzzGuardedLifter {
    type PlaceLabel = String;
    type TransitionLabel = String;
    type PlaceExt = ();
    type TransitionExt = ();
    type ArcExt = ();

    fn place_label(&self, place: &Place<FuzzGuardedSchema>) -> String {
        place.label.clone()
    }

    fn transition_label(&self, transition: &Transition<FuzzGuardedSchema>) -> String {
        transition.label.clone()
    }

    fn place_capacity(&self, place: &Place<FuzzGuardedSchema>) -> BoundedCapacity {
        place.capacity
    }

    fn place_ext(&self, place: &Place<FuzzGuardedSchema>) -> UniversalPlaceExt {
        let mut ext = UniversalPlaceExt::default();
        ext.metadata.insert("name".to_string(), place.name.clone());
        ext
    }

    fn transition_guard(&self, transition: &Transition<FuzzGuardedSchema>) -> Option<BoolExpr> {
        transition.guard.var.map(|v| BoolExpr::Cmp {
            op: CmpOp::Ge,
            lhs: Box::new(Expr::var(format!("x{}", v % 2))),
            rhs: Box::new(Expr::const_int(transition.guard.ge as i64)),
        })
    }

    fn transition_update(&self, transition: &Transition<FuzzGuardedSchema>) -> Option<VarUpdate> {
        transition.update.var.map(|v| {
            [(
                format!("x{}", v % 2),
                Expr::const_int(transition.update.delta as i64),
            )]
            .into_iter()
            .collect()
        })
    }

    fn transition_ext(&self, transition: &Transition<FuzzGuardedSchema>) -> UniversalTransitionExt {
        let mut ext = UniversalTransitionExt::default();
        ext.metadata
            .insert("label".to_string(), transition.label.clone());
        ext
    }

    fn data_store(&self) -> DataStoreSpec {
        let mut store = DataStoreSpec::new();
        store.init_vars.insert("x0".to_string(), DataVal::int(0));
        store.init_vars.insert("x1".to_string(), DataVal::int(0));
        store.domains.insert("x0".to_string(), (-2, 2));
        store.domains.insert("x1".to_string(), (-2, 2));
        store
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct FuzzLabel(Option<u8>);

impl NodeLabel for FuzzLabel {
    fn is_silent(&self) -> bool {
        self.0.is_none()
    }

    fn display_label(&self) -> Cow<'_, str> {
        match self.0 {
            None => Cow::Borrowed(""),
            Some(v) => Cow::Owned(format!("L{v}")),
        }
    }
}

#[derive(Arbitrary, Debug)]
struct FuzzArc {
    place: u8,
    transition: u8,
    dir: u8,
    bcast_to: u8,
    weight: u8,
}

#[derive(Arbitrary, Debug)]
struct FuzzSchemaSpec {
    mode: u8,
    n_places: u8,
    n_transitions: u8,
    tokens: Vec<u8>,
    caps: Vec<Option<u8>>,
    priorities: Vec<i16>,
    windows: Vec<(u8, u8)>,
    guards: Vec<(Option<u8>, i8)>,
    updates: Vec<(Option<u8>, i8)>,
    labels: Vec<Option<u8>>,
    init_extra: [i8; 2],
    arcs: Vec<FuzzArc>,
}

fn fuzz_ptpn_mode(spec: &FuzzSchemaSpec) {
    let np = (spec.n_places as usize % 5) + 1;
    let nt = (spec.n_transitions as usize % 4) + 1;
    let mut b: NetBuilder<FuzzPtpnSchema> = NetBuilder::new();
    let mut places = Vec::with_capacity(np);
    for i in 0..np {
        let tok = (spec.tokens.get(i).copied().unwrap_or(0) % 4) as usize;
        let cap = spec
            .caps
            .get(i)
            .copied()
            .flatten()
            .map(|c| ((c % 4) + 1) as usize);
        let policy = if i % 2 == 0 {
            CapacityPolicy::Reject
        } else {
            CapacityPolicy::Clamp
        };
        places.push(b.add_place_with(
            format!("p{i}"),
            (),
            BoundedCapacity::new(cap, policy),
            (),
            tok,
        ));
    }
    let mut trs = Vec::with_capacity(nt);
    for i in 0..nt {
        let prio = spec.priorities.get(i).copied().unwrap_or(0) % 4;
        let (lo, span) = spec.windows.get(i).copied().unwrap_or((0, 1));
        trs.push(b.add_transition_with(
            format!("t{i}"),
            (),
            FuzzRank(prio),
            FuzzWindow { lo, span },
            (),
            (),
            (),
        ));
    }
    let mut seen_bcast = BTreeSet::new();
    for arc in spec.arcs.iter().take(10) {
        let p = places[(arc.place as usize) % np];
        let t = trs[(arc.transition as usize) % nt];
        let dir = match arc.dir % 6 {
            0 => ArcDir::Input,
            1 => ArcDir::Output,
            2 => ArcDir::Read,
            3 => ArcDir::Inhibitor,
            4 => ArcDir::Reset,
            _ => {
                if !seen_bcast.insert((t, p)) {
                    continue;
                }
                ArcDir::Broadcast {
                    to: places[(arc.bcast_to as usize) % np],
                }
            }
        };
        let weight = if matches!(dir, ArcDir::Reset | ArcDir::Broadcast { .. }) {
            1
        } else {
            ((arc.weight % 3) + 1) as usize
        };
        b.add_arc(p, t, dir, weight);
    }

    let (net, init, ()) = b.into_parts();
    let cfg = AnalysisConfig {
        max_states: 128,
        ..AnalysisConfig::default()
    };

    let full = explore(&net, init.clone(), &cfg);
    let prio = explore(&net.with_priority(), init.clone(), &cfg);
    let _ = net.with_priority().enabled(&init);

    let mut events: Vec<CapacityClampEvent> = Vec::new();
    for t in &trs {
        let _ = net.fire_observed(&init, t, &mut events);
    }

    let _ = state_class_graph(&net, init.clone(), TpnSemantics::default(), &cfg);

    let prover = NetPInvariantProver::new(FarkasLimits { max_rows: 512 });
    for &p in &places {
        if matches!(
            prover.prove_net(&net, &init, &StructuralProperty::PlaceUnreachable { place: p }),
            StructuralVerdict::Proven { .. }
        ) {
            for m in &full.states {
                assert_eq!(m.tokens(p), 0);
            }
            for m in &prio.states {
                assert_eq!(m.tokens(p), 0);
            }
        }
    }
    if places.len() >= 2 {
        let (p1, p2) = (places[0], places[1]);
        if matches!(
            prover.prove_net(&net, &init, &StructuralProperty::MutualExclusion { p1, p2 }),
            StructuralVerdict::Proven { .. }
        ) {
            for m in &full.states {
                assert!(!(m.tokens(p1) > 0 && m.tokens(p2) > 0));
            }
            for m in &prio.states {
                assert!(!(m.tokens(p1) > 0 && m.tokens(p2) > 0));
            }
        }
    }

    let _ = check_net_state_equation_reachability(&net, &init, &[(PlaceId(0), 1)], &StubSolver);

    let ind = UnionIndependence(
        StructuralArcIndependence::from_net(&net, HashSet::new()),
        PriorityIndependence::from_net(&net),
    );
    let por = PorExplorer::new(
        cfg,
        PorPreservation::Safety,
        IndependenceAmpleSelector::new(ind),
    )
    .explore(&net, init.clone())
    .expect("PorExplorer on FuzzPtpnSchema");
    if !full.truncated {
        let full_set: HashSet<_> = full.states.iter().collect();
        for s in &por.states {
            assert!(full_set.contains(s));
        }
    }

    let lifted = UniversalModel::lift_from(
        &net,
        &init,
        |_| String::new(),
        |_| String::new(),
        |cap| *cap,
        |&p| p.0 as i32,
        |w| Some(TimingSpec::interval(w.firing_interval())),
    );
    assert!(lifted.validate().is_ok());
    let _ = RomeoCodec.export(&lifted);
}

fn fuzz_guarded_mode(spec: &FuzzSchemaSpec) {
    let np = (spec.n_places as usize % 5) + 1;
    let nt = (spec.n_transitions as usize % 4) + 1;
    let mut b: NetBuilder<FuzzGuardedSchema> = NetBuilder::new();
    let mut places = Vec::with_capacity(np);
    for i in 0..np {
        let tok = (spec.tokens.get(i).copied().unwrap_or(0) % 3) as usize;
        let cap = spec
            .caps
            .get(i)
            .copied()
            .flatten()
            .map(|c| ((c % 3) + 1) as usize);
        let policy = if i % 2 == 0 {
            CapacityPolicy::Reject
        } else {
            CapacityPolicy::Clamp
        };
        places.push(b.add_place_with(
            format!("p{i}"),
            format!("P{i}"),
            BoundedCapacity::new(cap, policy),
            (),
            tok,
        ));
    }
    let mut trs = Vec::with_capacity(nt);
    for i in 0..nt {
        let (gv, gge) = spec.guards.get(i).copied().unwrap_or((None, 0));
        let (uv, ud) = spec.updates.get(i).copied().unwrap_or((None, 0));
        let guard = FuzzGuard {
            var: gv.map(|v| v % 2),
            ge: gge.rem_euclid(5) - 2,
        };
        let update = FuzzUpdater {
            var: uv.map(|v| v % 2),
            delta: ud.rem_euclid(5) - 2,
        };
        trs.push(b.add_transition_with(
            format!("t{i}"),
            format!("T{i}"),
            (),
            (),
            guard,
            update,
            (),
        ));
    }
    let mut seen_bcast = BTreeSet::new();
    for arc in spec.arcs.iter().take(10) {
        let p = places[(arc.place as usize) % np];
        let t = trs[(arc.transition as usize) % nt];
        let dir = match arc.dir % 6 {
            0 => ArcDir::Input,
            1 => ArcDir::Output,
            2 => ArcDir::Read,
            3 => ArcDir::Inhibitor,
            4 => ArcDir::Reset,
            _ => {
                if !seen_bcast.insert((t, p)) {
                    continue;
                }
                ArcDir::Broadcast {
                    to: places[(arc.bcast_to as usize) % np],
                }
            }
        };
        let weight = if matches!(dir, ArcDir::Reset | ArcDir::Broadcast { .. }) {
            1
        } else {
            ((arc.weight % 2) + 1) as usize
        };
        b.add_arc(p, t, dir, weight);
    }

    let (net, init_m, ()) = b.into_parts();
    let init_extra = [
        spec.init_extra[0].rem_euclid(5) - 2,
        spec.init_extra[1].rem_euclid(5) - 2,
    ];
    let init_state = State::new(init_m.clone(), init_extra);
    let snet = StatefulNet::new(&net);
    let cfg = AnalysisConfig {
        max_states: 128,
        ..AnalysisConfig::default()
    };

    let full = explore(&snet, init_state.clone(), &cfg);
    let ind = UnionIndependence(
        StructuralArcIndependence::from_net(&net, HashSet::new()),
        DataVarIndependence::<u8>::from_net(&net, HashSet::new()),
    );
    let por = PorExplorer::new(
        cfg,
        PorPreservation::Safety,
        IndependenceAmpleSelector::new(ind),
    )
    .explore(&snet, init_state)
    .expect("PorExplorer on StatefulNet");
    if !full.truncated {
        let full_set: HashSet<_> = full.states.iter().collect();
        for s in &por.states {
            assert!(full_set.contains(s));
        }
    }

    let lifted = UniversalModel::lift_with(&net, &init_m, &FuzzGuardedLifter);
    assert!(lifted.validate().is_ok());
}

fn fuzz_labeled_mode(spec: &FuzzSchemaSpec) {
    let np = (spec.n_places as usize % 4) + 1;
    let nt = (spec.n_transitions as usize % 4) + 1;
    let mut b: NetBuilder<LabeledSchema<FuzzLabel, FuzzLabel>> = NetBuilder::new();
    let mut places = Vec::with_capacity(np);
    for i in 0..np {
        let tok = (spec.tokens.get(i).copied().unwrap_or(0) % 3) as usize;
        let lbl = FuzzLabel(spec.labels.get(i).copied().flatten().map(|v| v % 3));
        places.push(b.add_place_with(format!("p{i}"), lbl, (), (), tok));
    }
    let mut trs = Vec::with_capacity(nt);
    for i in 0..nt {
        let lbl = FuzzLabel(spec.labels.get(np + i).copied().flatten().map(|v| v % 3));
        trs.push(b.add_transition_with(format!("t{i}"), lbl, (), (), (), (), ()));
    }
    for arc in spec.arcs.iter().take(8) {
        let p = places[(arc.place as usize) % np];
        let t = trs[(arc.transition as usize) % nt];
        let dir = match arc.dir % 4 {
            0 => ArcDir::Input,
            1 => ArcDir::Output,
            2 => ArcDir::Read,
            _ => ArcDir::Inhibitor,
        };
        let weight = ((arc.weight % 2) + 1) as usize;
        b.add_arc(p, t, dir, weight);
    }

    let (net, init, ()) = b.into_parts();
    let cfg = AnalysisConfig {
        max_states: 64,
        ..AnalysisConfig::default()
    };

    let orig = explore(&net, init.clone(), &cfg);
    let mut pipe = NetReductionPipeline::new();
    pipe.add_rule(Box::new(DuplicateSilentNetTransitionRule));
    let red = net.reduce_with(&init, &pipe, &PreservedSet::new());
    let red_graph = explore(&red.net, red.initial.clone(), &cfg);
    if !orig.truncated && !red_graph.truncated {
        let orig_set: BTreeSet<&Marking> = orig.states.iter().collect();
        let red_set: BTreeSet<&Marking> = red_graph.states.iter().collect();
        assert_eq!(orig_set, red_set);
    }

    let _ = partition_places(&net, canonical);
    let labeling = PlaceLabeling::new(&net, canonical);
    let _ = labeling.count(&init);
    let _ = states_where(&net, &orig, canonical, |c| c.get(&FuzzLabel(Some(0))) > 0);
    let _ = unfired_labels_in(&net, &orig, canonical);

    let obligations = [
        ObligationSpec::Ctl {
            kind: "p0_nonempty",
            label: "EF p0".to_string(),
            formula: CtlFormula::Ef {
                arg: Box::new(CtlFormula::Atom { atom: "p0" }),
            },
        },
        ObligationSpec::Ltl {
            kind: "p0_inv",
            label: "G p0".to_string(),
            formula: LtlFormula::Always {
                arg: Box::new(LtlFormula::Atom { atom: "p0" }),
            },
        },
    ];
    let _ = check_obligations(
        &orig,
        &obligations,
        |m, _| m.tokens(places[0]) > 0,
        |a| (*a).to_string(),
        &NoFairnessAttribution,
    );

    let impl_edges: Vec<(usize, usize, Option<FuzzLabel>, usize)> = orig
        .edges
        .iter()
        .enumerate()
        .map(|(idx, &(u, v, t))| (u, v, net.transition(t).map(|tr| tr.label), idx))
        .collect();
    let spec_edges: Vec<(usize, usize, Option<FuzzLabel>)> = impl_edges
        .iter()
        .map(|&(u, v, l, _)| (u, v, l))
        .collect();
    let refl = check_stuttering_refinement(
        orig.state_count(),
        0,
        &impl_edges,
        orig.state_count(),
        0,
        &spec_edges,
        |_| false,
        |_| false,
        |_| false,
        false,
    );
    assert!(refl.simulated);
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(spec) = FuzzSchemaSpec::arbitrary(&mut u) else {
        return;
    };
    match spec.mode % 3 {
        0 => fuzz_ptpn_mode(&spec),
        1 => fuzz_guarded_mode(&spec),
        _ => fuzz_labeled_mode(&spec),
    }
});
