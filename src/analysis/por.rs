//! Stutter-preserving Partial-Order Reduction (Ample / Stubborn sets).
//!
//! Provides a lightweight, explorer-agnostic Ample-Set selector preserving:
//! - **Deadlocks (C0)**: `ample(s)` is empty iff `enabled(s)` is empty.
//! - **Independence (C1)**: Strict subsets only pick a thread's strictly
//!   thread-local steps (no shared-resource access, no cross-thread enable/disable).
//! - **Invisibility (C2)**: Strict subsets only fire steps invisible to active
//!   CTL/LTL-X atomic propositions.
//! - **Cycle proviso (C3)**: Prevents infinite postponement along cycles. In
//!   DFS, no successor of a strict subset may be on the current search stack;
//!   in BFS, every successor of a strict subset must be fresh (unvisited).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::Hash;

/// Independence & visibility summary for one enabled action at a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PorActionSig {
    /// Owning actor id, if any (`None` for global/environment steps).
    pub actor: Option<u32>,
    /// True when the action only mutates actor-local state and cannot touch
    /// shared state or enable/disable another actor.
    pub is_local_only: bool,
    /// True when firing the action can change any observed atomic proposition.
    pub is_visible: bool,
    /// Optional shared resource identifiers touched by the action.
    pub touched_resources: BTreeSet<u64>,
}

impl PorActionSig {
    pub fn local(actor: u32, is_visible: bool) -> Self {
        Self {
            actor: Some(actor),
            is_local_only: true,
            is_visible,
            touched_resources: BTreeSet::new(),
        }
    }

    pub fn shared(actor: Option<u32>, is_visible: bool, touched_resources: BTreeSet<u64>) -> Self {
        Self {
            actor,
            is_local_only: false,
            is_visible,
            touched_resources,
        }
    }

    /// Conservative syntactic independence check between two concurrent actions.
    pub fn is_independent_of(&self, other: &Self) -> bool {
        let Some(a1) = self.actor else {
            return false;
        };
        let Some(a2) = other.actor else {
            return false;
        };
        if a1 == a2 {
            return false;
        }
        if self.is_local_only || other.is_local_only {
            return true;
        }
        !self.touched_resources.is_empty()
            && !other.touched_resources.is_empty()
            && self.touched_resources.is_disjoint(&other.touched_resources)
    }
}

/// Selected subset of enabled step indices at a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmpleSelection {
    /// Indices into the caller's `enabled` slice.
    pub indices: Vec<usize>,
    /// True when a strict reduction (`indices.len() < enabled.len()`) was applied.
    pub reduced: bool,
}

/// Select an ample subset of `enabled` transitions.
///
/// The caller supplies `cycle_proviso_ok(&candidate_indices)` enforcing
/// condition **C3** (no infinite postponement along cycles — in DFS, no
/// candidate successor is on-stack; in BFS, every candidate successor is
/// unvisited).
pub fn select_ample_indices(
    enabled: &[PorActionSig],
    cycle_proviso_ok: impl Fn(&[usize]) -> bool,
) -> AmpleSelection {
    if enabled.len() <= 1 {
        return AmpleSelection {
            indices: (0..enabled.len()).collect(),
            reduced: false,
        };
    }

    // Group enabled step indices by actor.
    let mut by_actor: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (idx, sig) in enabled.iter().enumerate() {
        if let Some(actor) = sig.actor {
            by_actor.entry(actor).or_default().push(idx);
        }
    }

    // Prefer deterministic smallest ample set belonging to a single actor whose
    // steps are strictly local-only and invisible (guarantees C1 + C2).
    let mut candidates: Vec<Vec<usize>> = by_actor
        .into_values()
        .filter(|idxs| {
            !idxs.is_empty()
                && idxs.len() < enabled.len()
                && idxs
                    .iter()
                    .all(|&i| enabled[i].is_local_only && !enabled[i].is_visible)
        })
        .collect();
    candidates.sort_by_key(|idxs| (idxs.len(), idxs[0]));

    for idxs in candidates {
        if cycle_proviso_ok(&idxs) {
            return AmpleSelection {
                indices: idxs,
                reduced: true,
            };
        }
    }

    AmpleSelection {
        indices: (0..enabled.len()).collect(),
        reduced: false,
    }
}

/// Minimal transition-system trait for standalone POR graph exploration & tests.
pub trait PorSystem {
    type State: Clone + Eq + Hash;
    type Label: Clone;

    fn initial(&self) -> Self::State;
    fn enabled(&self, state: &Self::State) -> Vec<(Self::Label, PorActionSig, Self::State)>;
}

/// Result of standalone POR BFS exploration.
#[derive(Clone, Debug)]
pub struct PorGraph<S, L> {
    pub states: Vec<S>,
    pub edges: Vec<(usize, usize, L)>,
    pub deadlocks: Vec<usize>,
    pub truncated: bool,
}

/// Explore a [`PorSystem`] using Ample-Set Partial-Order Reduction (or full
/// expansion when `enable_por == false`).
pub fn explore_por<P: PorSystem>(
    system: &P,
    max_states: usize,
    enable_por: bool,
) -> PorGraph<P::State, P::Label> {
    if max_states == 0 {
        return PorGraph {
            states: Vec::new(),
            edges: Vec::new(),
            deadlocks: Vec::new(),
            truncated: true,
        };
    }

    let init = system.initial();
    let mut states = vec![init.clone()];
    let mut seen: HashMap<P::State, usize> = HashMap::new();
    seen.insert(init, 0);
    let mut edges = Vec::new();
    let mut deadlocks = Vec::new();
    let mut queue = VecDeque::from([0usize]);
    let mut truncated = false;

    while let Some(idx) = queue.pop_front() {
        if states.len() >= max_states {
            truncated = true;
            break;
        }
        let state = states[idx].clone();
        let enabled = system.enabled(&state);
        if enabled.is_empty() {
            deadlocks.push(idx);
            continue;
        }

        let selected_indices: Vec<usize> = if enable_por {
            let sigs: Vec<PorActionSig> = enabled.iter().map(|(_, sig, _)| sig.clone()).collect();
            select_ample_indices(&sigs, |cand| {
                // C3 (BFS): every candidate successor must be unvisited (`!seen`).
                cand.iter().all(|&i| !seen.contains_key(&enabled[i].2))
            })
            .indices
        } else {
            (0..enabled.len()).collect()
        };

        for step_idx in selected_indices {
            let (label, _, next) = enabled[step_idx].clone();
            if let Some(&target) = seen.get(&next) {
                edges.push((idx, target, label));
            } else if states.len() >= max_states {
                truncated = true;
            } else {
                let target = states.len();
                seen.insert(next.clone(), target);
                states.push(next);
                edges.push((idx, target, label));
                queue.push_back(target);
            }
        }
    }

    PorGraph {
        states,
        edges,
        deadlocks,
        truncated,
    }
}

// ──────────────────── State-Action Polymorphic POR ────────────────────

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::convert::Infallible;

use crate::net::{
    ArcDir, Net, NetSchema, PlaceId, TransitionId, TransitionPriority, VariableAccess,
};
use crate::universal::UniversalModel;

use super::{
    ActionTransition, AnalysisConfig, ReachabilityGraph, SearchStrategy, StateExplorer,
    TransitionSystem,
};

/// Temporal equivalence class preserved by partial-order reduction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PorPreservation {
    /// Preserves deadlocks and reachability/safety properties.
    #[default]
    Safety,
    /// Preserves deadlocks and linear-time stutter-invariant liveness (LTL-X).
    Liveness,
    /// Preserves branching-time equivalence (CTL*-X) via C4 singleton ample sets.
    Branching,
}

/// Polymorphic state- and action-aware independence & visibility oracle.
///
/// Supports arbitrary Petri-net formalisms (6-arc P/T, DPN data variables,
/// CPN bindings, static preemption priorities, and composed combinations).
pub trait IndependenceRelation<S, A> {
    /// Return `true` if `a1` and `a2` may interact (enable/disable or fail to
    /// commute) from `state`. Must be conservative (sound over-approximation).
    fn are_dependent(&self, state: &S, a1: &A, a2: &A) -> bool;

    /// Return `true` if firing `action` from `state` may change an observed
    /// atomic proposition (C2 invisibility).
    fn is_visible(&self, state: &S, action: &A) -> bool;
}

/// Structural 6-arc dependency relation derived from any [`Net<S>`].
///
/// Captures all `Input`, `Output`, `Read`, `Inhibitor`, `Reset`, and
/// `Broadcast` conflicts, including `Output`-vs-`Inhibitor`/`Reset`/`Broadcast`.
#[derive(Clone, Debug)]
pub struct StructuralArcIndependence {
    /// `mutated[t]` contains places modified by `Input`, `Output`, `Reset`, or
    /// `Broadcast` (both source and target).
    mutated: Vec<BTreeSet<PlaceId>>,
    /// `read_or_guard[t]` contains places inspected by `Input`, `Read`,
    /// `Inhibitor`, `Reset`, or `Broadcast`.
    touched: Vec<BTreeSet<PlaceId>>,
    /// Transitions explicitly marked visible to properties/detectors.
    visible: HashSet<TransitionId>,
}

impl StructuralArcIndependence {
    /// Build a conservative 6-arc independence table for `net`.
    pub fn from_net<S: NetSchema>(
        net: &Net<S>,
        visible: HashSet<TransitionId>,
    ) -> Self {
        let n = net.num_transitions();
        let mut mutated = vec![BTreeSet::new(); n];
        let mut touched = vec![BTreeSet::new(); n];
        for t in net.transition_ids() {
            let ti = t.index();
            for arc in net.arcs_for(t) {
                touched[ti].insert(arc.place);
                match arc.direction {
                    ArcDir::Input | ArcDir::Output | ArcDir::Reset => {
                        mutated[ti].insert(arc.place);
                    }
                    ArcDir::Broadcast { to } => {
                        mutated[ti].insert(arc.place);
                        mutated[ti].insert(to);
                        touched[ti].insert(to);
                    }
                    ArcDir::Read | ArcDir::Inhibitor => {}
                }
            }
        }
        Self {
            mutated,
            touched,
            visible,
        }
    }

    fn pair_dependent(&self, t1: TransitionId, t2: TransitionId) -> bool {
        if t1 == t2 {
            return true;
        }
        let i = t1.index();
        let j = t2.index();
        if i >= self.mutated.len() || j >= self.mutated.len() {
            return true;
        }
        !self.mutated[i].is_disjoint(&self.touched[j])
            || !self.mutated[j].is_disjoint(&self.touched[i])
    }
}

impl<S, A: ActionTransition> IndependenceRelation<S, A> for StructuralArcIndependence {
    fn are_dependent(&self, _state: &S, a1: &A, a2: &A) -> bool {
        self.pair_dependent(a1.transition_id(), a2.transition_id())
    }

    fn is_visible(&self, _state: &S, action: &A) -> bool {
        self.visible.contains(&action.transition_id())
    }
}

/// Variable read/write dependency relation parameterized by variable identifier
/// type `V` (defaults to `String`).
///
/// Works directly over any [`Net<S>`] whose guard, update, transition extension,
/// and arc inscription implement [`VariableAccess<V>`], as well as over any
/// [`UniversalModel`] via [`DataVarIndependence::from_model`].
///
/// Structured AST fields (`BoolExpr`, `VarUpdate`, `InputArcTerm`,
/// `TokenOutputTerm`) are analyzed automatically; opaque text fields
/// (`guard_expr`, `arc_expr`) must still be declared via `reads_vars`/`writes_vars`.
#[derive(Clone, Debug)]
pub struct DataVarIndependence<V = String> {
    reads: Vec<BTreeSet<V>>,
    writes: Vec<BTreeSet<V>>,
    visible: HashSet<TransitionId>,
}

impl<V: Clone + Ord> DataVarIndependence<V> {
    /// Build a conservative variable read/write independence table from any
    /// [`Net<S>`] whose variable-bearing components implement [`VariableAccess<V>`].
    pub fn from_net<S: NetSchema>(net: &Net<S>, visible: HashSet<TransitionId>) -> Self
    where
        S::Guard: VariableAccess<V>,
        S::Update: VariableAccess<V>,
        S::TransitionExt: VariableAccess<V>,
        S::ArcInscription: VariableAccess<V>,
    {
        let n = net.num_transitions();
        let mut reads = vec![BTreeSet::new(); n];
        let mut writes = vec![BTreeSet::new(); n];
        for t in &net.transitions {
            let ti = t.id.index();
            if ti >= n {
                continue;
            }
            reads[ti].extend(t.guard.read_vars());
            writes[ti].extend(t.guard.write_vars());
            reads[ti].extend(t.update.read_vars());
            writes[ti].extend(t.update.write_vars());
            reads[ti].extend(t.ext.read_vars());
            writes[ti].extend(t.ext.write_vars());
            for arc in net.arcs_for(t.id) {
                reads[ti].extend(arc.inscription.read_vars());
                writes[ti].extend(arc.inscription.write_vars());
            }
        }
        Self {
            reads,
            writes,
            visible,
        }
    }
}

impl DataVarIndependence<String> {
    /// Build a conservative data-variable independence table from `model`.
    pub fn from_model<PL, TL, PE, TE, AE>(
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        visible: HashSet<TransitionId>,
    ) -> Self {
        Self::from_net(&model.net, visible)
    }
}

impl<V: Ord, S, A: ActionTransition> IndependenceRelation<S, A> for DataVarIndependence<V> {
    fn are_dependent(&self, _state: &S, a1: &A, a2: &A) -> bool {
        let t1 = a1.transition_id().index();
        let t2 = a2.transition_id().index();
        if t1 >= self.writes.len() || t2 >= self.writes.len() {
            return true;
        }
        !self.writes[t1].is_disjoint(&self.writes[t2])
            || !self.writes[t1].is_disjoint(&self.reads[t2])
            || !self.writes[t2].is_disjoint(&self.reads[t1])
    }

    fn is_visible(&self, _state: &S, action: &A) -> bool {
        self.visible.contains(&action.transition_id())
    }
}

/// Static preemption-priority dependency relation: transitions with distinct
/// static priorities can preempt each other and are conservatively dependent.
#[derive(Clone, Debug)]
pub struct PriorityIndependence<P = i32> {
    priorities: Vec<P>,
}

impl<P: Ord> PriorityIndependence<P> {
    /// Build a static-priority independence table from any [`Net<S>`] whose
    /// `Priority` implements [`TransitionPriority<Priority = P>`].
    pub fn from_net<S: NetSchema>(net: &Net<S>) -> Self
    where
        S::Priority: TransitionPriority<Priority = P>,
    {
        let priorities = net
            .transitions
            .iter()
            .map(|t| t.priority.priority())
            .collect();
        Self { priorities }
    }
}

impl PriorityIndependence<i32> {
    /// Build a static-priority independence table from a [`UniversalModel`].
    pub fn from_model<PL, TL, PE, TE, AE>(model: &UniversalModel<PL, TL, PE, TE, AE>) -> Self {
        Self::from_net(&model.net)
    }
}

impl<S, A: ActionTransition, P: Ord> IndependenceRelation<S, A> for PriorityIndependence<P> {
    fn are_dependent(&self, _state: &S, a1: &A, a2: &A) -> bool {
        let t1 = a1.transition_id().index();
        let t2 = a2.transition_id().index();
        match (self.priorities.get(t1), self.priorities.get(t2)) {
            (Some(p1), Some(p2)) => p1 != p2,
            _ => true,
        }
    }

    fn is_visible(&self, _state: &S, _action: &A) -> bool {
        false
    }
}

/// Sound disjunction of two [`IndependenceRelation`]s (`dependent = i1 || i2`,
/// `visible = i1 || i2`), allowing multi-formalism composition (e.g. 6-arc +
/// data variables + static priorities).
#[derive(Clone, Debug)]
pub struct UnionIndependence<I1, I2>(pub I1, pub I2);

impl<S, A, I1, I2> IndependenceRelation<S, A> for UnionIndependence<I1, I2>
where
    I1: IndependenceRelation<S, A>,
    I2: IndependenceRelation<S, A>,
{
    fn are_dependent(&self, state: &S, a1: &A, a2: &A) -> bool {
        self.0.are_dependent(state, a1, a2) || self.1.are_dependent(state, a1, a2)
    }

    fn is_visible(&self, state: &S, action: &A) -> bool {
        self.0.is_visible(state, action) || self.1.is_visible(state, action)
    }
}

/// Pluggable ample-set selector parameterized by a [`TransitionSystem`].
pub trait AmpleSelector<TS: TransitionSystem> {
    /// Select a sound ample subset of `enabled` indices satisfying C0–C4
    /// under `preservation` and the caller-supplied `cycle_proviso_ok` check.
    fn select_ample(
        &self,
        state: &TS::State,
        enabled: &[TS::Action],
        preservation: PorPreservation,
        cycle_proviso_ok: &dyn Fn(&[usize]) -> bool,
    ) -> AmpleSelection;
}

/// Default [`AmpleSelector`] backed by any [`IndependenceRelation`].
#[derive(Clone, Debug)]
pub struct IndependenceAmpleSelector<I> {
    pub independence: I,
}

impl<I> IndependenceAmpleSelector<I> {
    /// Wrap an [`IndependenceRelation`] into an [`AmpleSelector`].
    pub fn new(independence: I) -> Self {
        Self { independence }
    }
}

impl<TS: TransitionSystem, I: IndependenceRelation<TS::State, TS::Action>> AmpleSelector<TS>
    for IndependenceAmpleSelector<I>
{
    fn select_ample(
        &self,
        state: &TS::State,
        enabled: &[TS::Action],
        preservation: PorPreservation,
        cycle_proviso_ok: &dyn Fn(&[usize]) -> bool,
    ) -> AmpleSelection {
        if enabled.len() <= 1 {
            return AmpleSelection {
                indices: (0..enabled.len()).collect(),
                reduced: false,
            };
        }

        // First try singleton invisible candidates (strictly satisfies C4 under Branching).
        for i in 0..enabled.len() {
            if self.independence.is_visible(state, &enabled[i]) {
                continue;
            }
            let independent_of_rest = (0..enabled.len()).all(|j| {
                j == i || !self.independence.are_dependent(state, &enabled[i], &enabled[j])
            });
            if independent_of_rest && cycle_proviso_ok(&[i]) {
                return AmpleSelection {
                    indices: vec![i],
                    reduced: true,
                };
            }
        }

        if preservation == PorPreservation::Branching {
            return AmpleSelection {
                indices: (0..enabled.len()).collect(),
                reduced: false,
            };
        }

        // For Safety/Liveness, attempt dependency-closed proper invisible subsets.
        for seed in 0..enabled.len() {
            if self.independence.is_visible(state, &enabled[seed]) {
                continue;
            }
            let mut subset = vec![seed];
            let mut in_subset = vec![false; enabled.len()];
            in_subset[seed] = true;
            let mut ok = true;
            let mut cursor = 0usize;
            while cursor < subset.len() {
                let u = subset[cursor];
                cursor += 1;
                for v in 0..enabled.len() {
                    if !in_subset[v]
                        && self.independence.are_dependent(state, &enabled[u], &enabled[v])
                    {
                        if self.independence.is_visible(state, &enabled[v]) {
                            ok = false;
                            break;
                        }
                        in_subset[v] = true;
                        subset.push(v);
                    }
                }
                if !ok || subset.len() == enabled.len() {
                    ok = false;
                    break;
                }
            }
            if ok && subset.len() < enabled.len() {
                subset.sort_unstable();
                if cycle_proviso_ok(&subset) {
                    return AmpleSelection {
                        indices: subset,
                        reduced: true,
                    };
                }
            }
        }

        AmpleSelection {
            indices: (0..enabled.len()).collect(),
            reduced: false,
        }
    }
}

/// Pluggable [`StateExplorer`] applying ample-set POR with C3 cycle proviso
/// (BFS unvisited / DFS on-stack) and full `truncated_frontier` tracking.
#[derive(Clone, Debug)]
pub struct PorExplorer<Sel> {
    pub config: AnalysisConfig,
    pub preservation: PorPreservation,
    pub selector: Sel,
}

impl<Sel> PorExplorer<Sel> {
    /// Construct a POR-enabled [`StateExplorer`].
    pub fn new(config: AnalysisConfig, preservation: PorPreservation, selector: Sel) -> Self {
        Self {
            config,
            preservation,
            selector,
        }
    }
}

impl<TS: TransitionSystem, Sel: AmpleSelector<TS>> StateExplorer<TS> for PorExplorer<Sel> {
    type Graph = ReachabilityGraph<TS::State, TS::Action>;
    type Error = Infallible;

    fn explore(&self, sys: &TS, initial: TS::State) -> Result<Self::Graph, Self::Error> {
        let mut states = Vec::new();
        let mut seen: HashMap<TS::State, usize> = HashMap::new();
        let mut edges = Vec::new();
        let mut preds = Vec::new();
        let mut blocked = Vec::new();
        let mut truncated = false;
        let mut truncated_frontier = Vec::new();

        if self.config.max_states == 0 {
            return Ok(ReachabilityGraph::from_parts(
                states, edges, 0, blocked, true, preds,
            ));
        }

        seen.insert(initial.clone(), 0);
        states.push(initial);
        preds.push(None);

        let mut pending = VecDeque::from([0usize]);
        let mut on_stack = HashSet::new();
        if self.config.strategy == SearchStrategy::Dfs {
            on_stack.insert(0usize);
        }

        while let Some(idx) = match self.config.strategy {
            SearchStrategy::Bfs => pending.pop_front(),
            SearchStrategy::Dfs => pending.pop_back(),
        } {
            let state = states[idx].clone();
            let enabled = sys.enabled_actions(&state);
            if enabled.is_empty() {
                blocked.push(idx);
                if self.config.strategy == SearchStrategy::Dfs {
                    on_stack.remove(&idx);
                }
                continue;
            }

            let successors: Vec<Option<TS::State>> = enabled
                .iter()
                .map(|a| sys.successor_action(&state, a))
                .collect();

            let selection = self.selector.select_ample(
                &state,
                &enabled,
                self.preservation,
                &|cand| match self.config.strategy {
                    SearchStrategy::Bfs => cand.iter().all(|&i| {
                        successors[i]
                            .as_ref()
                            .is_some_and(|next| !seen.contains_key(next))
                    }),
                    SearchStrategy::Dfs => cand.iter().all(|&i| {
                        successors[i]
                            .as_ref()
                            .is_some_and(|next| {
                                seen.get(next).is_none_or(|id| !on_stack.contains(id))
                            })
                    }),
                },
            );

            let mut hit_cap = false;
            for i in selection.indices {
                let Some(next) = successors[i].clone() else {
                    continue;
                };
                if let Some(&target) = seen.get(&next) {
                    edges.push((idx, target, enabled[i].clone()));
                } else if states.len() >= self.config.max_states {
                    truncated = true;
                    hit_cap = true;
                } else {
                    let target = states.len();
                    seen.insert(next.clone(), target);
                    states.push(next);
                    preds.push(Some((idx, enabled[i].clone())));
                    edges.push((idx, target, enabled[i].clone()));
                    pending.push_back(target);
                    if self.config.strategy == SearchStrategy::Dfs {
                        on_stack.insert(target);
                    }
                }
            }
            if hit_cap {
                truncated_frontier.push(idx);
            }
            if self.config.strategy == SearchStrategy::Dfs {
                on_stack.remove(&idx);
            }
        }

        if truncated {
            truncated_frontier.extend(pending.drain(..));
        }

        Ok(
            ReachabilityGraph::from_parts(states, edges, 0, blocked, truncated, preds)
                .with_truncated_frontier(truncated_frontier),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::temporal::{LtlFormula, check_ltl_graph};

    /// Benchmark system: `n_threads` threads each perform `local_steps`
    /// thread-local increments, then acquire a global lock (`shared == 0 -> 1`),
    /// update `completed += 1`, and release `shared = 0`.
    #[derive(Clone)]
    struct MultiThreadBench {
        n_threads: usize,
        local_steps: usize,
        spin_thread0: bool,
    }

    #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    struct BenchState {
        pcs: Vec<usize>,
        lock_held: bool,
        completed: usize,
    }

    impl PorSystem for MultiThreadBench {
        type State = BenchState;
        type Label = usize;

        fn initial(&self) -> Self::State {
            BenchState {
                pcs: vec![0; self.n_threads],
                lock_held: false,
                completed: 0,
            }
        }

        fn enabled(&self, s: &Self::State) -> Vec<(Self::Label, PorActionSig, Self::State)> {
            let mut out = Vec::new();
            for tid in 0..self.n_threads {
                let pc = s.pcs[tid];
                if self.spin_thread0 && tid == 0 && pc == 0 {
                    // Self-looping invisible local spin on thread 0 to test Cycle Proviso C3.
                    out.push((0, PorActionSig::local(0, false), s.clone()));
                    continue;
                }
                if pc < self.local_steps {
                    let mut next = s.clone();
                    next.pcs[tid] += 1;
                    out.push((tid, PorActionSig::local(tid as u32, false), next));
                } else if pc == self.local_steps {
                    if !s.lock_held {
                        let mut next = s.clone();
                        next.lock_held = true;
                        next.pcs[tid] += 1;
                        out.push((
                            tid,
                            PorActionSig::shared(Some(tid as u32), false, BTreeSet::from([1])),
                            next,
                        ));
                    }
                } else if pc == self.local_steps + 1 {
                    let mut next = s.clone();
                    next.lock_held = false;
                    next.completed += 1;
                    next.pcs[tid] += 1;
                    out.push((
                        tid,
                        PorActionSig::shared(Some(tid as u32), true, BTreeSet::from([1, 2])),
                        next,
                    ));
                }
            }
            out
        }
    }

    #[test]
    fn por_drastically_reduces_interleavings_and_preserves_ltl_x() {
        let sys = MultiThreadBench {
            n_threads: 4,
            local_steps: 4,
            spin_thread0: false,
        };
        let full = explore_por(&sys, 200_000, false);
        let reduced = explore_por(&sys, 200_000, true);

        assert!(!full.truncated);
        assert!(!reduced.truncated);
        assert!(
            reduced.states.len() * 5 < full.states.len(),
            "expected >5x reduction, got full={} reduced={}",
            full.states.len(),
            reduced.states.len()
        );
        // Terminal completion state is still reached, and no spurious deadlocks exist.
        assert_eq!(full.deadlocks.len(), reduced.deadlocks.len());
        assert!(reduced.states.iter().any(|s| s.completed == 4));

        // LTL-X check: F(all_completed) preserves verdict identically under POR.
        let ltl = LtlFormula::Eventually {
            arg: Box::new(LtlFormula::Atom { atom: 0usize }),
        };
        let check = |g: &PorGraph<BenchState, usize>| {
            let edges: Vec<(usize, usize, usize)> =
                g.edges.iter().enumerate().map(|(tag, &(u, v, _))| (u, v, tag)).collect();
            check_ltl_graph(
                g.states.len(),
                0,
                &edges,
                &ltl,
                &[],
                |s, _| g.states[s].completed == 4,
                |_| "all_completed".into(),
            )
            .satisfied
        };
        assert_eq!(check(&full), check(&reduced));
        assert!(check(&reduced));
    }

    #[test]
    fn cycle_proviso_c3_prevents_spin_loop_starvation() {
        let sys = MultiThreadBench {
            n_threads: 2,
            local_steps: 1,
            spin_thread0: true,
        };
        let reduced = explore_por(&sys, 1000, true);
        // Thread 0 spins in place (`s.clone()` is already in `seen`), so C3 must
        // fall back to full enabled set and let Thread 1 finish `completed == 1`.
        assert!(
            reduced.states.iter().any(|s| s.completed == 1),
            "Cycle Proviso C3 failed: Thread 1 was starved by Thread 0's local spin"
        );
    }

    #[test]
    fn bfs_cycle_proviso_rejects_partial_seen_candidate_preserving_ltl_x() {
        struct PartialSeenSys;
        impl PorSystem for PartialSeenSys {
            type State = (u8, u8);
            type Label = u8;

            fn initial(&self) -> Self::State {
                (0, 0)
            }

            fn enabled(&self, &(pc0, pc1): &Self::State) -> Vec<(u8, PorActionSig, (u8, u8))> {
                let mut out = Vec::new();
                match pc0 {
                    0 => out.push((0, PorActionSig::local(0, false), (1, pc1))),
                    1 => {
                        // One transition revisits (0, pc1) (already seen), the other advances to (2, pc1).
                        out.push((1, PorActionSig::local(0, false), (0, pc1)));
                        out.push((2, PorActionSig::local(0, false), (2, pc1)));
                    }
                    2 => out.push((3, PorActionSig::local(0, true), (3, pc1))),
                    _ => {}
                }
                if pc1 == 0 {
                    out.push((4, PorActionSig::local(1, true), (pc0, 1)));
                }
                out
            }
        }

        let full = explore_por(&PartialSeenSys, 100, false);
        let reduced = explore_por(&PartialSeenSys, 100, true);
        assert!(!full.truncated);
        assert!(!reduced.truncated);

        // LTL-X: F(q) -> F(a) where q := (pc1 == 1) and a := (pc0 == 3).
        // Because Thread 0 can cycle 0 <-> 1 after Thread 1 sets pc1 = 1, the formula is FALSE.
        let prop = LtlFormula::Implies {
            lhs: Box::new(LtlFormula::Eventually {
                arg: Box::new(LtlFormula::Atom { atom: "q" }),
            }),
            rhs: Box::new(LtlFormula::Eventually {
                arg: Box::new(LtlFormula::Atom { atom: "a" }),
            }),
        };
        let eval_on = |g: &PorGraph<(u8, u8), u8>| {
            let edges: Vec<(usize, usize, usize)> = g
                .edges
                .iter()
                .enumerate()
                .map(|(tag, &(u, v, _))| (u, v, tag))
                .collect();
            check_ltl_graph(
                g.states.len(),
                0,
                &edges,
                &prop,
                &[],
                |s, atom| match *atom {
                    "q" => g.states[s].1 == 1,
                    "a" => g.states[s].0 == 3,
                    _ => false,
                },
                |atom| (*atom).to_string(),
            )
            .satisfied
        };
        assert!(!eval_on(&full));
        assert!(!eval_on(&reduced));
    }

    #[test]
    fn explore_por_max_states_zero_returns_empty_truncated() {
        let sys = MultiThreadBench {
            n_threads: 2,
            local_steps: 1,
            spin_thread0: false,
        };
        let graph = explore_por(&sys, 0, true);
        assert!(graph.states.is_empty());
        assert!(graph.edges.is_empty());
        assert!(graph.deadlocks.is_empty());
        assert!(graph.truncated);
    }
}
