//! Finite-state temporal model checking (CTL and LTL with Justice / Compassion fairness).

mod ast;
mod ctl;
mod explain;
mod gba;
mod graph;
mod ltl;
pub mod traits;
mod vacuity;

pub use ast::{
    CtlFormula, FairnessConstraint, FairnessExpr, LassoTrace, LtlFormula, PastLtlFormula,
    TemporalCheckResult,
};
pub use ctl::{check_ctl, check_ctl_graph};
pub use explain::{explain_ctl, explain_ltl};
pub use ltl::{check_ltl, check_ltl_graph};
pub use traits::{
    ActionAtomEvaluator, AtomEvaluator, BuiltinCtlChecker, BuiltinLtlChecker,
    BuiltinPastLtlChecker, CtlChecker, FnAtomEvaluator, FnStepAtomEvaluator, LtlChecker,
    PastLtlChecker, TemporalError,
};
