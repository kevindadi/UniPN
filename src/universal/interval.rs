//! Dense-time interval types shared across `UniversalModel`, external codecs,
//! and the DBM state-class explorer (`analysis::tpn`).

use serde::{Deserialize, Serialize};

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
