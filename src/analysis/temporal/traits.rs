//! Pluggable temporal model-checking traits over arbitrary [`StateGraph`]s.
//!
//! [`AtomEvaluator`], [`CtlChecker`], and [`LtlChecker`] allow downstream
//! systems to plug in custom checkers (such as Fair-CTL, State-Event Fair-LTL,
//! or past-time monitors operating directly over CSR graphs) while retaining
//! UniPN's built-in [`BuiltinCtlChecker`] and [`BuiltinLtlChecker`] as
//! zero-dependency defaults.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::analysis::{ActionTransition, StateGraph};

use super::ast::{
    CtlFormula, FairnessConstraint, LassoTrace, LtlFormula, PastLtlFormula, TemporalCheckResult,
};
use super::ctl::check_ctl_graph;
use super::ltl::check_ltl_graph;

/// Error returned by a pluggable [`CtlChecker`] or [`LtlChecker`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemporalError {
    /// Checker does not support fairness constraints on this temporal logic.
    UnsupportedFairness { detail: String },
    /// Checker does not support a formula operator or atom kind.
    UnsupportedFormula { detail: String },
    /// Checker hit an internal resource or automaton-size bound.
    ResourceLimit { detail: String },
}

impl fmt::Display for TemporalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFairness { detail } => write!(f, "unsupported fairness: {detail}"),
            Self::UnsupportedFormula { detail } => write!(f, "unsupported formula: {detail}"),
            Self::ResourceLimit { detail } => write!(f, "temporal checker limit: {detail}"),
        }
    }
}

impl std::error::Error for TemporalError {}

/// Atomic proposition oracle supporting both state predicates and optional
/// state-event step predicates.
pub trait AtomEvaluator<A> {
    /// Evaluate `atom` at `state`.
    fn eval_state(&self, state: usize, atom: &A) -> bool;

    /// Evaluate `atom` on a concrete step `(from_state, edge_tag, to_state)`.
    ///
    /// Defaults to pure state evaluation at `from_state`, so state-only callers
    /// only need to implement [`Self::eval_state`], while State-Event checkers
    /// can override this method to evaluate edge predicates.
    fn eval_step(&self, from: usize, _edge_tag: usize, _to: usize, atom: &A) -> bool {
        self.eval_state(from, atom)
    }

    /// Batch-evaluate `atom` across states `0..num_states`. Checkers may call
    /// this instead of looping over [`Self::eval_state`] so bitset-backed
    /// evaluators can return precomputed masks in one pass.
    fn eval_state_set(&self, num_states: usize, atom: &A) -> Vec<bool> {
        (0..num_states).map(|s| self.eval_state(s, atom)).collect()
    }

    /// Human-readable text for `atom` used in explanations and vacuity reports.
    fn format_atom(&self, atom: &A) -> String;
}

/// Extension of [`AtomEvaluator`] that receives the full typed graph action
/// `&Act` (e.g. `FiredMode` bindings, timed delays, or stochastic labels)
/// instead of a bare `usize` edge tag.
pub trait ActionAtomEvaluator<Act, A>: AtomEvaluator<A> {
    /// Evaluate `atom` on step `(from, action, to)`.
    fn eval_action_step(&self, from: usize, _action: &Act, _to: usize, atom: &A) -> bool {
        self.eval_state(from, atom)
    }
}

/// Closure-backed [`ActionAtomEvaluator`] supporting both state and typed
/// action-step predicates.
pub struct FnStepAtomEvaluator<FState, FStep, FFmt> {
    eval_state: FState,
    eval_step: FStep,
    fmt: FFmt,
}

impl<FState, FStep, FFmt> FnStepAtomEvaluator<FState, FStep, FFmt> {
    /// Wrap state, action-step, and formatting closures into an evaluator.
    pub fn new(eval_state: FState, eval_step: FStep, fmt: FFmt) -> Self {
        Self {
            eval_state,
            eval_step,
            fmt,
        }
    }
}

impl<A, FState, FStep, FFmt> AtomEvaluator<A> for FnStepAtomEvaluator<FState, FStep, FFmt>
where
    FState: Fn(usize, &A) -> bool,
    FFmt: Fn(&A) -> String,
{
    fn eval_state(&self, state: usize, atom: &A) -> bool {
        (self.eval_state)(state, atom)
    }

    fn format_atom(&self, atom: &A) -> String {
        (self.fmt)(atom)
    }
}

impl<Act, A, FState, FStep, FFmt> ActionAtomEvaluator<Act, A>
    for FnStepAtomEvaluator<FState, FStep, FFmt>
where
    FState: Fn(usize, &A) -> bool,
    FStep: Fn(usize, &Act, usize, &A) -> bool,
    FFmt: Fn(&A) -> String,
{
    fn eval_action_step(&self, from: usize, action: &Act, to: usize, atom: &A) -> bool {
        (self.eval_step)(from, action, to, atom)
    }
}

/// Closure-backed [`AtomEvaluator`] for inline state-predicate checking.
pub struct FnAtomEvaluator<FEval, FFmt> {
    eval: FEval,
    fmt: FFmt,
}

impl<FEval, FFmt> FnAtomEvaluator<FEval, FFmt> {
    /// Wrap state-evaluation and formatting closures into an [`AtomEvaluator`].
    pub fn new(eval: FEval, fmt: FFmt) -> Self {
        Self { eval, fmt }
    }
}

impl<A, FEval, FFmt> AtomEvaluator<A> for FnAtomEvaluator<FEval, FFmt>
where
    FEval: Fn(usize, &A) -> bool,
    FFmt: Fn(&A) -> String,
{
    fn eval_state(&self, state: usize, atom: &A) -> bool {
        (self.eval)(state, atom)
    }

    fn format_atom(&self, atom: &A) -> String {
        (self.fmt)(atom)
    }
}

impl<Act, A, FEval, FFmt> ActionAtomEvaluator<Act, A> for FnAtomEvaluator<FEval, FFmt>
where
    FEval: Fn(usize, &A) -> bool,
    FFmt: Fn(&A) -> String,
{
}

/// Pluggable CTL / Fair-CTL model checker over any [`StateGraph`].
pub trait CtlChecker<G: StateGraph> {
    /// Verify `formula` on `graph` under optional `fairness` constraints using `eval`.
    fn check_ctl<A, E: AtomEvaluator<A>>(
        &self,
        graph: &G,
        formula: &CtlFormula<A>,
        fairness: &[FairnessConstraint<A>],
        eval: &E,
    ) -> Result<TemporalCheckResult, TemporalError>;
}

/// Pluggable LTL / Fair-LTL / State-Event LTL model checker over any [`StateGraph`].
pub trait LtlChecker<G: StateGraph> {
    /// Verify `formula` on `graph` under optional `fairness` constraints using `eval`.
    fn check_ltl<A, E: AtomEvaluator<A>>(
        &self,
        graph: &G,
        formula: &LtlFormula<A>,
        fairness: &[FairnessConstraint<A>],
        eval: &E,
    ) -> Result<TemporalCheckResult, TemporalError>;

    /// Action-aware variant supplying full `&G::Action` values to
    /// [`ActionAtomEvaluator::eval_action_step`]. Defaults to [`Self::check_ltl`].
    fn check_ltl_steps<A, E: ActionAtomEvaluator<G::Action, A>>(
        &self,
        graph: &G,
        formula: &LtlFormula<A>,
        fairness: &[FairnessConstraint<A>],
        eval: &E,
    ) -> Result<TemporalCheckResult, TemporalError> {
        self.check_ltl(graph, formula, fairness, eval)
    }
}

/// Pluggable past-time LTL monitor checking `G(past_body)` over any
/// [`StateGraph`] (no `ActionTransition` bound required).
pub trait PastLtlChecker<G: StateGraph> {
    /// Verify that `past_body` holds at every step along every execution path
    /// from `graph.initial_state()`.
    fn check_globally_past<A, E: ActionAtomEvaluator<G::Action, A>>(
        &self,
        graph: &G,
        past_body: &PastLtlFormula<A>,
        eval: &E,
    ) -> Result<TemporalCheckResult, TemporalError>;
}

/// Built-in bit-packed past-time LTL monitor (`u64` masks, up to 64 subformulas).
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinPastLtlChecker;

#[derive(Clone, Copy, Debug)]
enum PtOp {
    True,
    False,
    Atom(usize),
    Not(usize),
    And(usize, usize),
    Or(usize, usize),
    Implies(usize, usize),
    Yesterday(usize),
    Once(usize),
    Historically(usize),
    Since(usize, usize),
}

fn compile_past<'a, A>(
    f: &'a PastLtlFormula<A>,
    ops: &mut Vec<PtOp>,
    atoms: &mut Vec<&'a A>,
) -> usize {
    let op = match f {
        PastLtlFormula::True => PtOp::True,
        PastLtlFormula::False => PtOp::False,
        PastLtlFormula::Atom { atom } => {
            let idx = atoms.len();
            atoms.push(atom);
            PtOp::Atom(idx)
        }
        PastLtlFormula::Not { arg } => PtOp::Not(compile_past(arg, ops, atoms)),
        PastLtlFormula::And { args } => {
            let compiled: Vec<usize> = args.iter().map(|a| compile_past(a, ops, atoms)).collect();
            let mut it = compiled.into_iter();
            let Some(first) = it.next() else {
                let id = ops.len();
                ops.push(PtOp::True);
                return id;
            };
            return it.fold(first, |acc, r| {
                let id = ops.len();
                ops.push(PtOp::And(acc, r));
                id
            });
        }
        PastLtlFormula::Or { args } => {
            let compiled: Vec<usize> = args.iter().map(|a| compile_past(a, ops, atoms)).collect();
            let mut it = compiled.into_iter();
            let Some(first) = it.next() else {
                let id = ops.len();
                ops.push(PtOp::False);
                return id;
            };
            return it.fold(first, |acc, r| {
                let id = ops.len();
                ops.push(PtOp::Or(acc, r));
                id
            });
        }
        PastLtlFormula::Implies { lhs, rhs } => {
            let l = compile_past(lhs, ops, atoms);
            let r = compile_past(rhs, ops, atoms);
            PtOp::Implies(l, r)
        }
        PastLtlFormula::Yesterday { arg } => PtOp::Yesterday(compile_past(arg, ops, atoms)),
        PastLtlFormula::Once { arg } => PtOp::Once(compile_past(arg, ops, atoms)),
        PastLtlFormula::Historically { arg } => PtOp::Historically(compile_past(arg, ops, atoms)),
        PastLtlFormula::Since { lhs, rhs } => {
            let l = compile_past(lhs, ops, atoms);
            let r = compile_past(rhs, ops, atoms);
            PtOp::Since(l, r)
        }
    };
    let id = ops.len();
    ops.push(op);
    id
}

fn eval_past_step<A, G: StateGraph, E: ActionAtomEvaluator<G::Action, A>>(
    ops: &[PtOp],
    atoms: &[&A],
    prev_mask: u64,
    initialized: bool,
    from: usize,
    step: Option<(&G::Action, usize)>,
    eval: &E,
) -> u64 {
    let mut now_mask = 0u64;
    for (i, op) in ops.iter().enumerate() {
        let bit = |m: u64, idx: usize| ((m >> idx) & 1) != 0;
        let val = match *op {
            PtOp::True => true,
            PtOp::False => false,
            PtOp::Atom(ai) => match step {
                Some((act, to)) => eval.eval_action_step(from, act, to, atoms[ai]),
                None => eval.eval_state(from, atoms[ai]),
            },
            PtOp::Not(a) => !bit(now_mask, a),
            PtOp::And(a, b) => bit(now_mask, a) && bit(now_mask, b),
            PtOp::Or(a, b) => bit(now_mask, a) || bit(now_mask, b),
            PtOp::Implies(a, b) => !bit(now_mask, a) || bit(now_mask, b),
            PtOp::Yesterday(a) => initialized && bit(prev_mask, a),
            PtOp::Once(a) => bit(now_mask, a) || (initialized && bit(prev_mask, i)),
            PtOp::Historically(a) => bit(now_mask, a) && (!initialized || bit(prev_mask, i)),
            PtOp::Since(a, b) => {
                bit(now_mask, b) || (initialized && bit(now_mask, a) && bit(prev_mask, i))
            }
        };
        if val {
            now_mask |= 1u64 << i;
        }
    }
    now_mask
}

impl<G: StateGraph> PastLtlChecker<G> for BuiltinPastLtlChecker {
    fn check_globally_past<A, E: ActionAtomEvaluator<G::Action, A>>(
        &self,
        graph: &G,
        past_body: &PastLtlFormula<A>,
        eval: &E,
    ) -> Result<TemporalCheckResult, TemporalError> {
        if graph.state_count() == 0 {
            return Ok(TemporalCheckResult {
                satisfied: true,
                vacuous: false,
                vacuous_antecedents: Vec::new(),
                trace: None,
            });
        }
        let mut ops = Vec::new();
        let mut atoms = Vec::new();
        let root = compile_past(past_body, &mut ops, &mut atoms);
        if ops.len() > 64 {
            return Err(TemporalError::ResourceLimit {
                detail: format!(
                    "past-time LTL monitor supports at most 64 subformulas, got {}",
                    ops.len()
                ),
            });
        }

        type PastState = (usize, bool, u64);
        let init = graph.initial_state();
        let mut visited: HashSet<PastState> = HashSet::new();
        let mut parent: HashMap<PastState, (PastState, usize)> = HashMap::new();
        let mut q = VecDeque::new();
        let start = (init, false, 0u64);
        visited.insert(start);
        q.push_back(start);

        while let Some(node @ (s, initialized, prev_mask)) = q.pop_front() {
            let mut out_edges = Vec::new();
            graph.for_each_out_edge(s, |dst, act| out_edges.push((dst, act)));
            if out_edges.is_empty() {
                if !graph.is_truncated_frontier(s) {
                    let now_mask = eval_past_step::<A, G, E>(
                        &ops,
                        &atoms,
                        prev_mask,
                        initialized,
                        s,
                        None,
                        eval,
                    );
                    if ((now_mask >> root) & 1) == 0 {
                        let mut rev_states = vec![s];
                        let mut rev_edges = Vec::new();
                        let mut cur = node;
                        while let Some(&(prev_node, edge_idx)) = parent.get(&cur) {
                            rev_edges.push(edge_idx);
                            rev_states.push(prev_node.0);
                            cur = prev_node;
                        }
                        rev_states.reverse();
                        rev_edges.reverse();
                        return Ok(TemporalCheckResult {
                            satisfied: false,
                            vacuous: false,
                            vacuous_antecedents: Vec::new(),
                            trace: Some(LassoTrace {
                                prefix_states: rev_states,
                                prefix_edges: rev_edges,
                                cycle_states: Vec::new(),
                                cycle_edges: Vec::new(),
                            }),
                        });
                    }
                    let next_node = (s, true, now_mask);
                    if visited.insert(next_node) {
                        parent.insert(next_node, (node, 0));
                        q.push_back(next_node);
                    }
                }
                continue;
            }

            for (edge_idx, (dst, act)) in out_edges.into_iter().enumerate() {
                let now_mask = eval_past_step::<A, G, E>(
                    &ops,
                    &atoms,
                    prev_mask,
                    initialized,
                    s,
                    Some((&act, dst)),
                    eval,
                );
                if ((now_mask >> root) & 1) == 0 {
                    let mut rev_states = vec![dst, s];
                    let mut rev_edges = vec![edge_idx];
                    let mut cur = node;
                    while let Some(&(prev_node, pe)) = parent.get(&cur) {
                        rev_edges.push(pe);
                        rev_states.push(prev_node.0);
                        cur = prev_node;
                    }
                    rev_states.reverse();
                    rev_edges.reverse();
                    return Ok(TemporalCheckResult {
                        satisfied: false,
                        vacuous: false,
                        vacuous_antecedents: Vec::new(),
                        trace: Some(LassoTrace {
                            prefix_states: rev_states,
                            prefix_edges: rev_edges,
                            cycle_states: Vec::new(),
                            cycle_edges: Vec::new(),
                        }),
                    });
                }
                let next_node = (dst, true, now_mask);
                if visited.insert(next_node) {
                    parent.insert(next_node, (node, edge_idx));
                    q.push_back(next_node);
                }
            }
        }

        Ok(TemporalCheckResult {
            satisfied: true,
            vacuous: false,
            vacuous_antecedents: Vec::new(),
            trace: None,
        })
    }
}

/// Built-in CTL checker backed by [`check_ctl_graph`].
///
/// Rejects non-empty `fairness` slices with [`TemporalError::UnsupportedFairness`]
/// rather than silently dropping fairness assumptions.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinCtlChecker;

impl<G: StateGraph> CtlChecker<G> for BuiltinCtlChecker
where
    G::Action: ActionTransition,
{
    fn check_ctl<A, E: AtomEvaluator<A>>(
        &self,
        graph: &G,
        formula: &CtlFormula<A>,
        fairness: &[FairnessConstraint<A>],
        eval: &E,
    ) -> Result<TemporalCheckResult, TemporalError> {
        if !fairness.is_empty() {
            return Err(TemporalError::UnsupportedFairness {
                detail: "BuiltinCtlChecker does not support Fair-CTL constraints; supply a custom CtlChecker".to_string(),
            });
        }
        let edges = graph.transition_edges();
        Ok(check_ctl_graph(
            graph.state_count(),
            graph.initial_state(),
            &edges,
            formula,
            |s, a| eval.eval_state(s, a),
            |a| eval.format_atom(a),
        ))
    }
}

/// Built-in fair-LTL checker backed by [`check_ltl_graph`].
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinLtlChecker;

impl<G: StateGraph> LtlChecker<G> for BuiltinLtlChecker
where
    G::Action: ActionTransition,
{
    fn check_ltl<A, E: AtomEvaluator<A>>(
        &self,
        graph: &G,
        formula: &LtlFormula<A>,
        fairness: &[FairnessConstraint<A>],
        eval: &E,
    ) -> Result<TemporalCheckResult, TemporalError> {
        let edges = graph.transition_edges();
        Ok(check_ltl_graph(
            graph.state_count(),
            graph.initial_state(),
            &edges,
            formula,
            fairness,
            |s, a| eval.eval_state(s, a),
            |a| eval.format_atom(a),
        ))
    }
}
