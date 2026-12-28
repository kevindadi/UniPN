//! Dense-time interval re-exports and symbolic parametric intervals shared
//! across `UniversalModel`, external codecs, and the DBM state-class explorer.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub use crate::net::time::{Interval, IntervalError, UpperBound};

use super::expr::{ConcreteVal, Expr, Val, eval_expr_with_params};

/// Symbolic or concrete endpoint used by [`ParamInterval`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SymEndpoint {
    /// Concrete non-negative integer bound.
    Const(u64),
    /// Symbolic parameter expression evaluating to a non-negative integer.
    Expr(Expr),
}

impl SymEndpoint {
    /// Whether this endpoint references any symbolic [`Expr::Param`].
    pub fn has_params(&self) -> bool {
        match self {
            Self::Const(_) => false,
            Self::Expr(expr) => expr.has_params(),
        }
    }

    /// Collect all symbolic parameter names referenced by this endpoint.
    pub fn collect_params(&self, out: &mut BTreeSet<String>) {
        if let Self::Expr(expr) = self {
            expr.collect_params(out);
        }
    }

    /// Evaluate this endpoint against a parameter valuation.
    pub fn eval_u64(&self, params: &BTreeMap<String, Val>) -> Result<u64, String> {
        match self {
            Self::Const(v) => Ok(*v),
            Self::Expr(expr) => {
                let vars = BTreeMap::new();
                match eval_expr_with_params(expr, &vars, params) {
                    Val::Concrete(ConcreteVal::Int(n)) if n >= 0 => Ok(n as u64),
                    other => Err(format!(
                        "symbolic time endpoint must evaluate to non-negative integer, got {other}"
                    )),
                }
            }
        }
    }
}

/// Dense-time interval whose endpoints may reference symbolic parameters.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParamInterval {
    pub lower: SymEndpoint,
    pub lower_open: bool,
    /// `None` denotes positive infinity `+inf`.
    pub upper: Option<(SymEndpoint, bool)>,
}

impl From<Interval<u64>> for ParamInterval {
    fn from(iv: Interval<u64>) -> Self {
        Self {
            lower: SymEndpoint::Const(iv.lower),
            lower_open: iv.lower_open,
            upper: match iv.upper {
                UpperBound::Finite { value, open } => Some((SymEndpoint::Const(value), open)),
                UpperBound::Infinity => None,
            },
        }
    }
}

impl ParamInterval {
    /// Whether either endpoint references a symbolic parameter.
    pub fn has_params(&self) -> bool {
        self.lower.has_params()
            || self
                .upper
                .as_ref()
                .is_some_and(|(endpoint, _)| endpoint.has_params())
    }

    /// Collect all symbolic parameter names referenced by either endpoint.
    pub fn collect_params(&self, out: &mut BTreeSet<String>) {
        self.lower.collect_params(out);
        if let Some((endpoint, _)) = &self.upper {
            endpoint.collect_params(out);
        }
    }

    /// Convert to a concrete [`Interval`] when neither endpoint contains parameters.
    pub fn as_concrete(&self) -> Result<Option<Interval<u64>>, IntervalError> {
        if self.has_params() {
            return Ok(None);
        }
        let empty = BTreeMap::new();
        let lower = self
            .lower
            .eval_u64(&empty)
            .map_err(|_| IntervalError::Empty)?;
        let upper = match &self.upper {
            None => UpperBound::Infinity,
            Some((endpoint, open)) => UpperBound::Finite {
                value: endpoint.eval_u64(&empty).map_err(|_| IntervalError::Empty)?,
                open: *open,
            },
        };
        Interval::new(lower, self.lower_open, upper).map(Some)
    }

    /// Evaluate both endpoints under `params` and validate the resulting [`Interval`].
    pub fn instantiate(&self, params: &BTreeMap<String, Val>) -> Result<Interval<u64>, String> {
        let lower = self.lower.eval_u64(params)?;
        let upper = match &self.upper {
            None => UpperBound::Infinity,
            Some((endpoint, open)) => UpperBound::Finite {
                value: endpoint.eval_u64(params)?,
                open: *open,
            },
        };
        Interval::new(lower, self.lower_open, upper)
            .map_err(|_| format!("instantiated interval is empty (lower={lower})"))
    }
}
