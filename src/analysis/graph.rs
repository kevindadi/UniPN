//! Extensible state-graph and reachability-explorer traits.
//!
//! [`StateGraph`] and [`BidirStateGraph`] decouple downstream analyses
//! (deadlock classification, dead-transition detection, label queries, and
//! pluggable CTL/LTL checkers) from UniPN's default [`ReachabilityGraph`] so
//! callers can supply custom high-performance representations such as
//! Compressed Sparse Row (CSR) state graphs.
//!
//! [`StateExplorer`] abstracts state-space exploration so callers can swap in
//! bit-packed markings, partial-order reduction, or parallel work-stealing
//! explorers while speaking the same trait contract.

use std::collections::{BTreeMap, HashSet};
use std::convert::Infallible;

use crate::net::{Net, NetSchema, TransitionId};
use crate::universal::{DataVal, FiredMode, Interval};

use super::{
    ActionTransition, AnalysisConfig, ReachabilityGraph, TransitionSystem, explore_ts,
    explore_ts_with_stop,
};

/// Read-only state-space graph interface implemented by [`ReachabilityGraph`]
/// and custom downstream state-graph representations.
pub trait StateGraph {
    type State;
    type Action: Clone;

    /// Total number of discovered states.
    fn state_count(&self) -> usize;

    /// Total number of directed transition edges.
    fn edge_count(&self) -> usize;

    /// Index of the initial state (`0` in standard graphs).
    fn initial_state(&self) -> usize;

    /// Borrow state `index`, or `None` if out of bounds.
    fn state(&self, index: usize) -> Option<&Self::State>;

    /// Invoke `f(target_state, action)` for every outgoing edge of `state`.
    fn for_each_out_edge(&self, state: usize, f: impl FnMut(usize, Self::Action));

    /// Indices of states with zero enabled actions (candidate deadlocks).
    fn blocked_states(&self) -> &[usize];

    /// Indices of unexpanded or partially expanded frontier states left when
    /// exploration stopped early (empty on complete graphs).
    fn truncated_states(&self) -> &[usize] {
        &[]
    }

    /// Whether exploration stopped early due to a state cap or fail-fast cutoff.
    fn is_truncated(&self) -> bool;

    /// Whether `state` is an unexpanded or partially expanded truncation frontier.
    fn is_truncated_frontier(&self, state: usize) -> bool {
        self.truncated_states().binary_search(&state).is_ok()
    }

    /// Reconstruct an action sequence reaching `target` from [`Self::initial_state`].
    fn trace_to(&self, target: usize) -> Vec<Self::Action>;

    /// Collect all outgoing `(target_state, action)` edges from `state`.
    fn out_edges_vec(&self, state: usize) -> Vec<(usize, Self::Action)> {
        let mut out = Vec::new();
        self.for_each_out_edge(state, |dst, act| out.push((dst, act)));
        out
    }

    /// Collect all `(src, dst, transition_index)` edges in the graph.
    fn transition_edges(&self) -> Vec<(usize, usize, usize)>
    where
        Self::Action: ActionTransition,
    {
        let mut edges = Vec::with_capacity(self.edge_count());
        for src in 0..self.state_count() {
            self.for_each_out_edge(src, |dst, act| {
                edges.push((src, dst, act.transition_id().index()));
            });
        }
        edges
    }

    /// Collect the set of [`TransitionId`]s that fired on at least one edge.
    fn fired_transition_set(&self) -> HashSet<TransitionId>
    where
        Self::Action: ActionTransition,
    {
        let mut fired = HashSet::new();
        for src in 0..self.state_count() {
            self.for_each_out_edge(src, |_, act| {
                fired.insert(act.transition_id());
            });
        }
        fired
    }
}

/// Extension of [`StateGraph`] for graphs exposing reverse (incoming) adjacency.
pub trait BidirStateGraph: StateGraph {
    /// Invoke `f(source_state, action)` for every incoming edge targeting `state`.
    fn for_each_in_edge(&self, state: usize, f: impl FnMut(usize, Self::Action));

    /// Collect all incoming `(source_state, action)` edges targeting `state`.
    fn in_edges_vec(&self, state: usize) -> Vec<(usize, Self::Action)> {
        let mut inc = Vec::new();
        self.for_each_in_edge(state, |src, act| inc.push((src, act)));
        inc
    }
}

impl<S, A: Clone> StateGraph for ReachabilityGraph<S, A> {
    type State = S;
    type Action = A;

    fn state_count(&self) -> usize {
        self.states.len()
    }

    fn edge_count(&self) -> usize {
        self.edges.len()
    }

    fn initial_state(&self) -> usize {
        self.initial
    }

    fn state(&self, index: usize) -> Option<&Self::State> {
        self.states.get(index)
    }

    fn for_each_out_edge(&self, state: usize, mut f: impl FnMut(usize, Self::Action)) {
        for (src, dst, act) in &self.edges {
            if *src == state {
                f(*dst, act.clone());
            }
        }
    }

    fn blocked_states(&self) -> &[usize] {
        &self.blocked
    }

    fn truncated_states(&self) -> &[usize] {
        &self.truncated_frontier
    }

    fn is_truncated(&self) -> bool {
        self.truncated
    }

    fn trace_to(&self, target: usize) -> Vec<Self::Action> {
        ReachabilityGraph::trace_to(self, target)
    }

    fn transition_edges(&self) -> Vec<(usize, usize, usize)>
    where
        Self::Action: ActionTransition,
    {
        self.edges
            .iter()
            .map(|(src, dst, act)| (*src, *dst, act.transition_id().index()))
            .collect()
    }

    fn fired_transition_set(&self) -> HashSet<TransitionId>
    where
        Self::Action: ActionTransition,
    {
        self.edges
            .iter()
            .map(|(_, _, act)| act.transition_id())
            .collect()
    }
}

impl<S, A: Clone> BidirStateGraph for ReachabilityGraph<S, A> {
    fn for_each_in_edge(&self, state: usize, mut f: impl FnMut(usize, Self::Action)) {
        for (src, dst, act) in &self.edges {
            if *dst == state {
                f(*src, act.clone());
            }
        }
    }
}

/// Pluggable reachability explorer constructing a [`StateGraph`] for any
/// [`TransitionSystem`].
pub trait StateExplorer<TS: TransitionSystem> {
    type Graph: StateGraph<State = TS::State, Action = TS::Action>;
    type Error;

    /// Explore reachable states of `sys` starting from `initial`.
    fn explore(&self, sys: &TS, initial: TS::State) -> Result<Self::Graph, Self::Error>;
}

/// Built-in BFS/DFS [`StateExplorer`] backed by [`explore_ts`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuiltinExplorer {
    pub config: AnalysisConfig,
}

impl BuiltinExplorer {
    /// Construct a built-in explorer with the given `config`.
    pub fn new(config: AnalysisConfig) -> Self {
        Self { config }
    }

    /// Explore reachable states of `sys` stopping early whenever `stop` returns `true`.
    pub fn explore_with_stop<TS: TransitionSystem, SC: StopCondition<TS::State>>(
        &self,
        sys: &TS,
        initial: TS::State,
        stop: &SC,
    ) -> ReachabilityGraph<TS::State, TS::Action> {
        explore_ts_with_stop(sys, initial, &self.config, stop)
    }
}

/// Early-stopping predicate evaluated on each expanded state during exploration.
pub trait StopCondition<S> {
    /// Return `true` to halt exploration immediately and mark remaining queued
    /// states as truncated frontier nodes.
    fn should_stop(&self, state: &S, state_idx: usize, is_blocked: bool) -> bool;
}

/// Default [`StopCondition`] that never stops early.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NeverStop;

impl<S> StopCondition<S> for NeverStop {
    #[inline]
    fn should_stop(&self, _state: &S, _state_idx: usize, _is_blocked: bool) -> bool {
        false
    }
}

/// Closure-backed [`StopCondition`].
pub struct FnStopCondition<F>(pub F);

impl<S, F: Fn(&S, usize, bool) -> bool> StopCondition<S> for FnStopCondition<F> {
    #[inline]
    fn should_stop(&self, state: &S, state_idx: usize, is_blocked: bool) -> bool {
        (self.0)(state, state_idx, is_blocked)
    }
}

/// Optional binding metadata exposed by higher-order (CPN/DPN) actions.
pub trait BoundAction: ActionTransition {
    /// Variable binding associated with this fired action, if any.
    fn action_binding(&self) -> Option<&BTreeMap<String, DataVal>> {
        None
    }
}

impl BoundAction for TransitionId {}

impl BoundAction for FiredMode {
    fn action_binding(&self) -> Option<&BTreeMap<String, DataVal>> {
        Some(&self.binding)
    }
}

/// Optional stochastic firing weight/rate metadata carried by an action.
pub trait WeightedAction {
    /// Relative immediate firing weight, if defined.
    fn action_weight(&self) -> Option<f64> {
        None
    }

    /// Exponential firing rate, if defined.
    fn action_rate(&self) -> Option<f64> {
        None
    }
}

/// Optional dense-time firing interval metadata carried by an action.
pub trait TimedAction {
    /// Relative firing interval, if defined.
    fn action_interval(&self) -> Option<Interval> {
        None
    }
}

/// Strongly Connected Component (SCC) and Bottom SCC (BSCC) condensation of
/// any [`StateGraph`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SccDecomposition {
    /// All SCCs discovered by iterative Tarjan's algorithm (each non-empty).
    pub sccs: Vec<Vec<usize>>,
    /// Maps `state_idx -> scc_index`.
    pub state_to_scc: Vec<usize>,
    /// Indices into `sccs` with zero outgoing edges to any other SCC.
    pub bsccs: Vec<usize>,
    /// Bottom SCCs containing a cycle (`len > 1` or explicit self-loop).
    pub nontrivial_bsccs: Vec<usize>,
    /// True iff the graph is non-truncated and consists of a single SCC.
    pub is_reversible: bool,
    /// True iff the graph is non-truncated and has a unique BSCC.
    pub has_home_state: bool,
}

/// Compute SCCs, BSCCs, reversibility, and home-state existence over any
/// [`StateGraph`] using iterative Tarjan's algorithm (stack-safe on deep graphs).
pub fn compute_sccs_in<G: StateGraph>(graph: &G) -> SccDecomposition {
    let n = graph.state_count();
    let mut index = vec![usize::MAX; n];
    let mut lowlink = vec![usize::MAX; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut next_idx = 0usize;
    let mut sccs: Vec<Vec<usize>> = Vec::new();
    let mut state_to_scc = vec![usize::MAX; n];
    let mut has_self_loop = vec![false; n];

    struct Frame {
        v: usize,
        pos: usize,
        succs: Vec<usize>,
    }

    let collect_succs = |v: usize, self_loops: &mut [bool]| -> Vec<usize> {
        let mut out = Vec::new();
        graph.for_each_out_edge(v, |dst, _| {
            if dst < n {
                if dst == v {
                    self_loops[v] = true;
                }
                out.push(dst);
            }
        });
        out
    };

    for start in 0..n {
        if index[start] != usize::MAX {
            continue;
        }
        index[start] = next_idx;
        lowlink[start] = next_idx;
        next_idx += 1;
        stack.push(start);
        on_stack[start] = true;
        let succs = collect_succs(start, &mut has_self_loop);
        let mut call_stack = vec![Frame {
            v: start,
            pos: 0,
            succs,
        }];

        while let Some(top) = call_stack.last_mut() {
            if top.pos < top.succs.len() {
                let w = top.succs[top.pos];
                top.pos += 1;
                if index[w] == usize::MAX {
                    index[w] = next_idx;
                    lowlink[w] = next_idx;
                    next_idx += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    let w_succs = collect_succs(w, &mut has_self_loop);
                    call_stack.push(Frame {
                        v: w,
                        pos: 0,
                        succs: w_succs,
                    });
                } else if on_stack[w] {
                    lowlink[top.v] = lowlink[top.v].min(index[w]);
                }
            } else {
                let v = top.v;
                call_stack.pop();
                if let Some(parent) = call_stack.last() {
                    lowlink[parent.v] = lowlink[parent.v].min(lowlink[v]);
                }
                if lowlink[v] == index[v] {
                    let scc_id = sccs.len();
                    let mut comp = Vec::new();
                    while let Some(w) = stack.pop() {
                        on_stack[w] = false;
                        state_to_scc[w] = scc_id;
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    sccs.push(comp);
                }
            }
        }
    }

    let mut is_bscc = vec![true; sccs.len()];
    for s in 0..n {
        let su = state_to_scc[s];
        graph.for_each_out_edge(s, |dst, _| {
            if dst < n && state_to_scc[dst] != su {
                is_bscc[su] = false;
            }
        });
    }

    let mut bsccs = Vec::new();
    let mut nontrivial_bsccs = Vec::new();
    for (id, comp) in sccs.iter().enumerate() {
        if is_bscc[id] {
            bsccs.push(id);
            if comp.len() > 1 || (comp.len() == 1 && has_self_loop[comp[0]]) {
                nontrivial_bsccs.push(id);
            }
        }
    }

    let is_reversible = !graph.is_truncated() && sccs.len() == 1;
    let has_home_state = !graph.is_truncated() && bsccs.len() == 1;

    SccDecomposition {
        sccs,
        state_to_scc,
        bsccs,
        nontrivial_bsccs,
        is_reversible,
        has_home_state,
    }
}

impl<TS: TransitionSystem> StateExplorer<TS> for BuiltinExplorer {
    type Graph = ReachabilityGraph<TS::State, TS::Action>;
    type Error = Infallible;

    fn explore(&self, sys: &TS, initial: TS::State) -> Result<Self::Graph, Self::Error> {
        Ok(explore_ts(sys, initial, &self.config))
    }
}

/// Classify blocked states of any [`StateGraph`] into deadlocks using `is_deadlock`.
pub fn find_deadlocks_in<G: StateGraph>(
    graph: &G,
    is_deadlock: impl Fn(&G::State) -> bool,
) -> Vec<usize> {
    graph
        .blocked_states()
        .iter()
        .copied()
        .filter(|&idx| graph.state(idx).is_some_and(&is_deadlock))
        .collect()
}

/// Return transitions of `net` that never fired on any edge of `graph`, in ID order.
pub fn unfired_transitions_in<S: NetSchema, G: StateGraph>(
    net: &Net<S>,
    graph: &G,
) -> Vec<TransitionId>
where
    G::Action: ActionTransition,
{
    let fired = graph.fired_transition_set();
    let mut dead: Vec<TransitionId> = net
        .transition_ids()
        .filter(|t| !fired.contains(t))
        .collect();
    dead.sort_by_key(|t| t.index());
    dead
}
