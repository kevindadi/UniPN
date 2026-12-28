//! Pluggable temporal model-checking traits over arbitrary [`StateGraph`]s.
//!
//! [`AtomEvaluator`], [`CtlChecker`], and [`LtlChecker`] allow downstream
//! systems to plug in custom checkers (such as Fair-CTL, State-Event Fair-LTL,
//! or past-time monitors operating directly over CSR graphs) while retaining
//! UniPN's built-in [`BuiltinCtlChecker`] and [`BuiltinLtlChecker`] as
//! zero-dependency defaults.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::analysis::{ActionTransition, StateGraph};

use super::ast::{CtlFormula, FairnessConstraint, LtlFormula, TemporalCheckResult};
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

    /// Human-readable text for `atom` used in explanations and vacuity reports.
    fn format_atom(&self, atom: &A) -> String;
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
