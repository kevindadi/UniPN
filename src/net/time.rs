//! Generic dense-time interval types shared across Petri-net schemas,
//! external codecs, and the DBM state-class explorer (`analysis::tpn`).

use std::fmt;

use serde::{Deserialize, Serialize};

/// A finite upper bound of a dense-time interval: a value with an open or
/// closed endpoint.
///
/// `+inf` is a separate variant so that an open upper bound is structural for
/// infinity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UpperBound<T = u64> {
    /// A finite upper bound, open (`value` excluded) or closed (included).
    Finite { value: T, open: bool },
    /// Positive infinity (always an open upper bound).
    Infinity,
}

/// A dense-time interval parameterized by its endpoint type `T` (defaults to `u64`).
///
/// Legality is judged in dense time: the interval is non-empty iff
/// `lower < upper`, or `lower == upper` with both endpoints closed. Thus
/// `(0, 1)` and `[1, 1]` are valid, while `[1, 1)` is rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Interval<T = u64> {
    pub lower: T,
    pub lower_open: bool,
    pub upper: UpperBound<T>,
}

/// Why an [`Interval`] was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntervalError {
    /// The interval has an empty dense-time domain (for example `[1, 1)`).
    Empty,
}

impl<T: Ord> Interval<T> {
    /// Validate and build an interval, rejecting empty dense-time domains.
    pub fn new(lower: T, lower_open: bool, upper: UpperBound<T>) -> Result<Self, IntervalError> {
        match &upper {
            UpperBound::Finite { value, open } => {
                if lower < *value || (lower == *value && !lower_open && !*open) {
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
    pub fn closed(a: T, b: T) -> Self {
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
    pub fn open(a: T, b: T) -> Self {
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
    pub fn left_open(a: T, b: T) -> Self {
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
    pub fn right_open(a: T, b: T) -> Self {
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
    pub fn unbounded(a: T) -> Self {
        Self {
            lower: a,
            lower_open: false,
            upper: UpperBound::Infinity,
        }
    }

    /// Whether the interval has a non-empty dense-time domain.
    pub fn is_valid(&self) -> bool {
        match &self.upper {
            UpperBound::Finite { value, open } => {
                self.lower < *value || (self.lower == *value && !self.lower_open && !*open)
            }
            UpperBound::Infinity => true,
        }
    }

    /// Whether every point in `other` is contained within `self`.
    pub fn encloses(self, other: Self) -> bool {
        let lower_ok = self.lower < other.lower
            || (self.lower == other.lower && (!self.lower_open || other.lower_open));
        let upper_ok = match (&self.upper, &other.upper) {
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
            ) => ov < sv || (ov == sv && (!*so || *oo)),
        };
        lower_ok && upper_ok
    }
}

impl<T: fmt::Display> fmt::Display for Interval<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}, {}{}",
            if self.lower_open { "(" } else { "[" },
            self.lower,
            match &self.upper {
                UpperBound::Finite { value, .. } => value.to_string(),
                UpperBound::Infinity => "inf".to_string(),
            },
            match &self.upper {
                UpperBound::Finite { open, .. } if *open => ")",
                UpperBound::Finite { .. } => "]",
                UpperBound::Infinity => ")",
            }
        )
    }
}
