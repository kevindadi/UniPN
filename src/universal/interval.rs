//! Dense-time interval types shared across `UniversalModel`, external codecs,
//! and the DBM state-class explorer (`analysis::tpn`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::expr::{ConcreteVal, Expr, Val, eval_expr_with_params};

/// A finite upper bound of a dense-time interval: a value with an open or
/// closed endpoint.
///
/// `+inf` is a separate variant so that an open upper bound is structural for
/// infinity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UpperBound {
    /// A finite upper bound, open (`value` excluded) or closed (included).
    Finite { value: u64, open: bool },
    /// Positive infinity (always an open upper bound).
    Infinity,
}

/// A dense-time interval with non-negative integer endpoints.
///
/// Legality is judged in dense time: the interval is non-empty iff
/// `lower < upper`, or `lower == upper` with both endpoints closed. Thus
/// `(0, 1)` and `[1, 1]` are valid, while `[1, 1)` is rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Interval {
    pub lower: u64,
    pub lower_open: bool,
    pub upper: UpperBound,
}

/// Why an [`Interval`] was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntervalError {
    /// The interval has an empty dense-time domain (for example `[1, 1)`).
    Empty,
}

impl Interval {
    /// Validate and build an interval, rejecting empty dense-time domains.
    pub fn new(lower: u64, lower_open: bool, upper: UpperBound) -> Result<Self, IntervalError> {
        match upper {
            UpperBound::Finite { value, open } => {
                if lower < value || (lower == value && !lower_open && !open) {
                    Ok(Self {
                        lower,
                        lower_open,
                        upper,
                    })
                } else {
                    Err(IntervalError::Empty)
                }
            }
            UpperBound::Infinity => Ok(Self {
                lower,
                lower_open,
                upper,
            }),
        }
    }

    /// The closed interval `[a, b]`.
    pub fn closed(a: u64, b: u64) -> Self {
        Self {
            lower: a,
            lower_open: false,
            upper: UpperBound::Finite {
                value: b,
                open: false,
            },
        }
    }

    /// The open interval `(a, b)`.
    pub fn open(a: u64, b: u64) -> Self {
        Self {
            lower: a,
            lower_open: true,
            upper: UpperBound::Finite {
                value: b,
                open: true,
            },
        }
    }

    /// The half-open interval `(a, b]`.
    pub fn left_open(a: u64, b: u64) -> Self {
        Self {
            lower: a,
            lower_open: true,
            upper: UpperBound::Finite {
                value: b,
                open: false,
            },
        }
    }

    /// The half-open interval `[a, b)`.
    pub fn right_open(a: u64, b: u64) -> Self {
        Self {
            lower: a,
            lower_open: false,
            upper: UpperBound::Finite {
                value: b,
                open: true,
            },
        }
    }

    /// The unbounded interval `[a, +inf)`.
    pub fn unbounded(a: u64) -> Self {
        Self {
            lower: a,
            lower_open: false,
            upper: UpperBound::Infinity,
        }
    }

    /// Whether the interval has a non-empty dense-time domain.
    pub fn is_valid(&self) -> bool {
        match self.upper {
            UpperBound::Finite { value, open } => {
                self.lower < value || (self.lower == value && !self.lower_open && !open)
            }
            UpperBound::Infinity => true,
        }
    }

    /// Whether every point in `other` is contained within `self`.
    pub fn encloses(self, other: Self) -> bool {
        let lower_ok = self.lower < other.lower
            || (self.lower == other.lower && (!self.lower_open || other.lower_open));
        let upper_ok = match (self.upper, other.upper) {
            (UpperBound::Infinity, _) => true,
            (UpperBound::Finite { .. }, UpperBound::Infinity) => false,
            (
                UpperBound::Finite {
                    value: sv,
                    open: so,
                },
                UpperBound::Finite {
                    value: ov,
                    open: oo,
                },
            ) => ov < sv || (ov == sv && (!so || oo)),
        };
        lower_ok && upper_ok
    }
}

impl std::fmt::Display for Interval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}{}, {}{}",
            if self.lower_open { "(" } else { "[" },
            self.lower,
            match self.upper {
                UpperBound::Finite { value, .. } => value.to_string(),
                UpperBound::Infinity => "inf".to_string(),
            },
            match self.upper {
                UpperBound::Finite { open, .. } if open => ")",
                UpperBound::Finite { .. } => "]",
                UpperBound::Infinity => ")",
            }
        )
    }
}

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

impl From<Interval> for ParamInterval {
    fn from(iv: Interval) -> Self {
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
    pub fn as_concrete(&self) -> Result<Option<Interval>, IntervalError> {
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
    pub fn instantiate(&self, params: &BTreeMap<String, Val>) -> Result<Interval, String> {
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
