//! Integration tests for generic `UniversalModel<PL, TL>` labels and
//! extensible analysis traits (`StateGraph`, `BidirStateGraph`, `StateExplorer`,
//! `NetReducer`, `AtomEvaluator`, `CtlChecker`, `LtlChecker`).

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use unipn::{
    AnalysisConfig, AtomEvaluator, BackendVerdict, BidirStateGraph, BoundedCapacity,
    BuiltinCtlChecker, BuiltinExplorer, BuiltinLtlChecker, BuiltinLpnBackend, CtlChecker,
    CtlFormula, ExternalCodec, FairnessConstraint, FnAtomEvaluator, GenericUniversalBuilder,
    IdentityReducer, LtlChecker, LtlFormula, Marking, Net, NetReducer, NetSchema, NodeLabel,
    PlaceId, PnmlCodec, PreservedSet, ProfileFlag, QuerySpec, ReductionOutput, StateExplorer,
    StateGraph, TemporalError, TransitionId, UniversalBuilder, UniversalPlaceExt,
    find_deadlocks_in, unfired_transitions_in,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum DomainPlace {
    ThreadEntry { unit: u32 },
    ThreadExit { unit: u32 },
    Mutex { res_id: u32, name: String },
}

impl NodeLabel for DomainPlace {
    fn is_silent(&self) -> bool {
        false
    }

    fn display_label(&self) -> Cow<'_, str> {
        match self {
            Self::ThreadEntry { unit } => Cow::Owned(format!("entry_u{unit}")),
            Self::ThreadExit { unit } => Cow::Owned(format!("exit_u{unit}")),
            Self::Mutex { name, .. } => Cow::Borrowed(name.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum DomainAction {
    Noop,
    Lock { unit: u32, res_id: u32 },
    Unlock { unit: u32, res_id: u32 },
}

impl NodeLabel for DomainAction {
    fn is_silent(&self) -> bool {
        matches!(self, Self::Noop)
    }

    fn display_label(&self) -> Cow<'_, str> {
        match self {
            Self::Noop => Cow::Borrowed(""),
            Self::Lock { unit, res_id } => Cow::Owned(format!("lock(u{unit},r{res_id})")),
            Self::Unlock { unit, res_id } => Cow::Owned(format!("unlock(u{unit},r{res_id})")),
        }
    }
}

#[test]
fn generic_universal_model_carries_typed_metadata_and_erases_for_codecs() {
    let mut b: GenericUniversalBuilder<DomainPlace, DomainAction> = GenericUniversalBuilder::new();
    let p_entry = b.add_place_with(
        "entry",
        DomainPlace::ThreadEntry { unit: 0 },
        BoundedCapacity::clamp(1),
        UniversalPlaceExt::default(),
        unipn::TokenInit::Count(1),
    );
    let p_mid = b.add_place_with(
        "mid",
        DomainPlace::ThreadEntry { unit: 0 },
        BoundedCapacity::clamp(1),
        UniversalPlaceExt::default(),
        unipn::TokenInit::Count(0),
    );
    let p_exit = b.add_place_with(
        "exit",
        DomainPlace::ThreadExit { unit: 0 },
        BoundedCapacity::clamp(1),
        UniversalPlaceExt::default(),
        unipn::TokenInit::Count(0),
    );
    let p_mtx = b.add_place_with(
        "mtx",
        DomainPlace::Mutex {
            res_id: 7,
            name: "state_mtx".into(),
        },
        BoundedCapacity::clamp(1),
        UniversalPlaceExt::default(),
        unipn::TokenInit::Count(1),
    );

    let t_lock = b.add_transition_labeled("lock", DomainAction::Lock { unit: 0, res_id: 7 });
    let t_noop = b.add_transition_labeled("noop", DomainAction::Noop);
    let t_unlock = b.add_transition_labeled("unlock", DomainAction::Unlock { unit: 0, res_id: 7 });
    b.add_input(p_entry, t_lock, 1);
    b.add_input(p_mtx, t_lock, 1);
    b.add_output(t_lock, p_mid, 1);
    b.add_input(p_mid, t_noop, 1);
    b.add_output(t_noop, p_mid, 1);
    b.add_input(p_mid, t_unlock, 1);
    b.add_output(t_unlock, p_mtx, 1);
    b.add_output(t_unlock, p_exit, 1);

    let model = b.build_model();
    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.net.transitions[t_noop.index()].observable_label().is_none());
    assert_eq!(
        model.net.transitions[t_lock.index()].observable_label(),
        Some(&DomainAction::Lock { unit: 0, res_id: 7 })
    );
    assert_eq!(
        model.net.places[p_mtx.index()].label,
        DomainPlace::Mutex {
            res_id: 7,
            name: "state_mtx".into(),
        }
    );

    // Caller supplies domain-specific terminal check (Token on `exit` is normal termination).
    let res = BuiltinLpnBackend::default().verify_with_deadlock(
        &model,
        &QuerySpec::DeadlockFreedom,
        |m| m.tokens(p_exit) == 0,
    );
    assert_eq!(res.verdict, BackendVerdict::Satisfied);
    assert!(res.degradations.is_exact());

    let erased = model.erase_labels();
    assert_eq!(erased.validate(), Ok(()));
    assert_eq!(erased.net.places[p_mtx.index()].label, "state_mtx");
    assert_eq!(erased.net.transitions[t_noop.index()].label, "");
    assert_eq!(erased.net.transitions[t_lock.index()].label, "lock(u0,r7)");
    let (pnml, id_map, _deg) = PnmlCodec.export(&erased).expect("PNML export");
    assert!(pnml.contains("state_mtx"));
    assert_eq!(id_map.place_to_ext.len(), 4);

    let red = model.reduce_with(&IdentityReducer, &PreservedSet::new());
    assert_eq!(red.model, model);
    assert_eq!(red.removed_places, 0);
}

struct CustomCsrGraph {
    states: Vec<Marking>,
    out_adj: Vec<Vec<(usize, TransitionId)>>,
    in_adj: Vec<Vec<(usize, TransitionId)>>,
    blocked: Vec<usize>,
    parent: Vec<Option<(usize, TransitionId)>>,
}

impl StateGraph for CustomCsrGraph {
    type State = Marking;
    type Action = TransitionId;

    fn state_count(&self) -> usize {
        self.states.len()
    }

    fn edge_count(&self) -> usize {
        self.out_adj.iter().map(Vec::len).sum()
    }

    fn initial_state(&self) -> usize {
        0
    }

    fn state(&self, index: usize) -> Option<&Self::State> {
        self.states.get(index)
    }

    fn for_each_out_edge(&self, state: usize, mut f: impl FnMut(usize, Self::Action)) {
        if let Some(edges) = self.out_adj.get(state) {
            for &(dst, tid) in edges {
                f(dst, tid);
            }
        }
    }

    fn blocked_states(&self) -> &[usize] {
        &self.blocked
    }

    fn is_truncated(&self) -> bool {
        false
    }

    fn trace_to(&self, target: usize) -> Vec<Self::Action> {
        let mut out = Vec::new();
        let mut cur = target;
        while let Some(Some((p, t))) = self.parent.get(cur) {
            out.push(*t);
            cur = *p;
        }
        out.reverse();
        out
    }
}

impl BidirStateGraph for CustomCsrGraph {
    fn for_each_in_edge(&self, state: usize, mut f: impl FnMut(usize, Self::Action)) {
        if let Some(edges) = self.in_adj.get(state) {
            for &(src, tid) in edges {
                f(src, tid);
            }
        }
    }
}

struct DropDeadTransitionReducer;

impl<S: NetSchema> NetReducer<S> for DropDeadTransitionReducer
where
    S::Token: Clone,
    S::PlaceLabel: Clone,
    S::Capacity: Clone,
    S::PlaceExt: Clone,
    S::TransitionLabel: Clone,
    S::Priority: Clone,
    S::Timing: Clone,
    S::Guard: Clone,
    S::Update: Clone,
    S::TransitionExt: Clone,
    S::ArcTiming: Clone,
    S::ArcInscription: Clone,
    S::ArcExt: Clone,
{
    fn reduce(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        preserved: &PreservedSet,
    ) -> ReductionOutput<S> {
        let mut keep_t = Vec::new();
        let mut transition_map = vec![None; net.num_transitions()];
        for t in &net.transitions {
            let has_arcs = net.arcs_for(t.id).next().is_some();
            if has_arcs || preserved.is_transition_preserved(t.id) {
                let new_id = TransitionId(keep_t.len());
                transition_map[t.id.index()] = Some(new_id);
                let mut nt = t.clone();
                nt.id = new_id;
                keep_t.push(nt);
            }
        }
        let arcs = net
            .arcs()
            .iter()
            .filter_map(|a| {
                let nt = transition_map[a.transition.index()]?;
                let mut na = a.clone();
                na.transition = nt;
                Some(na)
            })
            .collect();
        let removed_transitions = net.num_transitions() - keep_t.len();
        let place_map = (0..net.num_places()).map(|i| Some(PlaceId(i))).collect();
        ReductionOutput {
            net: Net::from_parts(net.places.clone(), keep_t, arcs),
            initial: initial.clone(),
            place_map,
            transition_map,
            removed_places: 0,
            removed_transitions,
        }
    }
}

#[test]
fn custom_state_graph_reducer_explorer_and_temporal_traits_work_end_to_end() {
    let mut b = UniversalBuilder::new();
    let p0 = b.add_labeled_place("p0", "start", 1);
    let p1 = b.add_labeled_place("p1", "done", 0);
    let t_step = b.add_labeled_transition("step", "step");
    let _t_isolated = b.add_labeled_transition("unused", "unused");
    b.add_input(p0, t_step, 1);
    b.add_output(t_step, p1, 1);
    let model = b.build_model();

    let reduced = model.reduce_with(&DropDeadTransitionReducer, &PreservedSet::new());
    assert_eq!(reduced.removed_transitions, 1);
    assert_eq!(reduced.model.net.num_transitions(), 1);

    let explorer = BuiltinExplorer::new(AnalysisConfig::default());
    let init_m = reduced.model.initial_count_marking().unwrap();
    let builtin_graph = explorer.explore(&reduced.model.net, init_m).unwrap();
    assert_eq!(StateGraph::state_count(&builtin_graph), 2);
    assert!(find_deadlocks_in(&builtin_graph, |m| m.tokens(p1) == 0).is_empty());
    assert!(unfired_transitions_in(&reduced.model.net, &builtin_graph).is_empty());

    let csr = CustomCsrGraph {
        states: vec![Marking::new(vec![1, 0]), Marking::new(vec![0, 1])],
        out_adj: vec![vec![(1, TransitionId(0))], vec![]],
        in_adj: vec![vec![], vec![(0, TransitionId(0))]],
        blocked: vec![1],
        parent: vec![None, Some((0, TransitionId(0)))],
    };
    assert_eq!(csr.in_edges_vec(1), vec![(0, TransitionId(0))]);
    assert_eq!(csr.trace_to(1), vec![TransitionId(0)]);

    let eval = FnAtomEvaluator::new(
        |s: usize, atom: &&str| match *atom {
            "done" => csr.state(s).is_some_and(|m| m.tokens(p1) == 1),
            _ => false,
        },
        |atom: &&str| (*atom).to_string(),
    );
    assert!(eval.eval_step(1, 0, 1, &"done"));

    let ctl_formula = CtlFormula::Af {
        arg: Box::new(CtlFormula::Atom { atom: "done" }),
    };
    let ctl_res = BuiltinCtlChecker
        .check_ctl(&csr, &ctl_formula, &[], &eval)
        .expect("CTL check on custom CSR graph");
    assert!(ctl_res.satisfied);

    let fair_err = BuiltinCtlChecker
        .check_ctl(
            &csr,
            &ctl_formula,
            &[FairnessConstraint::Justice { atom: "done" }],
            &eval,
        )
        .expect_err("BuiltinCtlChecker must reject fairness");
    assert!(matches!(fair_err, TemporalError::UnsupportedFairness { .. }));

    let ltl_formula = LtlFormula::Eventually {
        arg: Box::new(LtlFormula::Atom { atom: "done" }),
    };
    let ltl_res = BuiltinLtlChecker
        .check_ltl(&csr, &ltl_formula, &[], &eval)
        .expect("LTL check on custom CSR graph");
    assert!(ltl_res.satisfied);
}
