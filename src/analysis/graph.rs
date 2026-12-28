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

use std::collections::HashSet;
use std::convert::Infallible;

use crate::net::{Net, TransitionId};

use super::{ActionTransition, AnalysisConfig, ReachabilityGraph, TransitionSystem, explore_ts};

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

    /// Whether exploration stopped early due to a state cap or fail-fast cutoff.
    fn is_truncated(&self) -> bool;

    /// Whether `state` is an unexpanded or partially expanded truncation frontier.
    fn is_truncated_frontier(&self, _state: usize) -> bool {
        false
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
pub fn unfired_transitions_in<PK, TK, AK, G: StateGraph>(
    net: &Net<PK, TK, AK>,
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
