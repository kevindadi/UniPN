//! Generalized Timed & Stochastic Petri Net (GTSPN) payload types.
//!
//! Stochastic Petri nets share the structural timing model of timed Petri nets:
//! every valid firing delay [`Distribution`] induces a non-negative real
//! support interval (`support()`), while adding optional memory/stopwatch
//! policies ([`ClockPolicy`]), urgency, and arc age intervals ([`ArcTiming`]).
//!
//! Integer endpoints follow [`Interval`]. When a continuous
//! distribution has fractional finite endpoints (`Deterministic` or `Uniform`),
//! [`Distribution::support_enclosure`] returns the sound outer integer hull
//! tagged with [`ApproximationKind::OverApprox`].

use std::fmt;

use serde::{Deserialize, Serialize};

use super::interval::{Interval, ParamInterval, UpperBound};

use super::profile::ApproximationKind;

/// Clock memory and stopwatch policy when a transition becomes disabled or
/// another transition fires.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClockPolicy {
    /// Reset the transition's firing clock whenever it loses enabling
    /// (Merlin-Farber TPN and standard SPN semantics).
    #[default]
    EnablingMemory,
    /// Freeze the transition's firing clock while disabled (equivalent to
    /// Romeo stopwatch TPN, PTPN `suspendable`, and ORIS age memory).
    AgeMemory,
    /// Resample the firing delay on every state change (ORIS resampling policy).
    Resampling,
}

/// Validation failure returned by [`Distribution`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DistributionError {
    /// A floating-point parameter was `NaN` or infinite.
    NonFiniteParameter { field: &'static str },
    /// A strictly positive parameter was `<= 0`.
    NonPositiveParameter { field: &'static str },
    /// A non-negative parameter was `< 0`.
    NegativeParameter { field: &'static str },
    /// An Erlang stage count was `0`.
    ZeroStages,
    /// Interval endpoints were inverted (`lo > hi`) or empty.
    InvalidBounds,
    /// A finite parameter exceeded the representable `u64` endpoint range.
    OutOfRange { field: &'static str },
}

impl fmt::Display for DistributionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteParameter { field } => write!(f, "parameter '{field}' must be finite"),
            Self::NonPositiveParameter { field } => {
                write!(f, "parameter '{field}' must be strictly positive")
            }
            Self::NegativeParameter { field } => {
                write!(f, "parameter '{field}' must be non-negative")
            }
            Self::ZeroStages => write!(f, "Erlang distribution requires at least 1 stage"),
            Self::InvalidBounds => write!(f, "distribution bounds or support interval are invalid"),
            Self::OutOfRange { field } => {
                write!(f, "parameter '{field}' exceeds representable u64 range")
            }
        }
    }
}

impl std::error::Error for DistributionError {}

/// Stochastic firing delay distribution attached to a [`TimingSpec`].
///
/// Every variant maps to a canonical [`Interval`] support via
/// [`Distribution::support_enclosure`] or [`Distribution::support`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Distribution {
    /// Zero-delay immediate transition with relative firing `weight` and `priority`.
    Immediate { weight: f64, priority: i32 },
    /// Exact deterministic delay.
    Deterministic { delay: f64 },
    /// Memoryless exponential distribution with firing `rate > 0`.
    Exponential { rate: f64 },
    /// Uniform density over `[lo, hi]`.
    Uniform { lo: f64, hi: f64 },
    /// `stages`-phase Erlang distribution with phase `rate > 0`.
    Erlang { stages: u32, rate: f64 },
    /// Piecewise exponential-polynomial density (ORIS / SIRIO).
    ExpPolynomial { support: Interval, formula: String },
    /// Lossless escape hatch for arbitrary external distributions.
    General {
        support: Interval,
        kind: String,
        params_json: String,
    },
}

fn check_positive_finite(value: f64, field: &'static str) -> Result<(), DistributionError> {
    if !value.is_finite() {
        return Err(DistributionError::NonFiniteParameter { field });
    }
    if value <= 0.0 {
        return Err(DistributionError::NonPositiveParameter { field });
    }
    Ok(())
}

fn check_non_negative_u64_f64(value: f64, field: &'static str) -> Result<(), DistributionError> {
    if !value.is_finite() {
        return Err(DistributionError::NonFiniteParameter { field });
    }
    if value < 0.0 {
        return Err(DistributionError::NegativeParameter { field });
    }
    if value >= (u64::MAX as f64) {
        return Err(DistributionError::OutOfRange { field });
    }
    Ok(())
}

impl Distribution {
    /// Validate distribution parameters and support interval bounds.
    pub fn validate(&self) -> Result<(), DistributionError> {
        match self {
            Self::Immediate { weight, .. } => check_positive_finite(*weight, "weight"),
            Self::Deterministic { delay } => check_non_negative_u64_f64(*delay, "delay"),
            Self::Exponential { rate } => check_positive_finite(*rate, "rate"),
            Self::Uniform { lo, hi } => {
                check_non_negative_u64_f64(*lo, "lo")?;
                check_non_negative_u64_f64(*hi, "hi")?;
                if lo > hi {
                    return Err(DistributionError::InvalidBounds);
                }
                Ok(())
            }
            Self::Erlang { stages, rate } => {
                if *stages == 0 {
                    return Err(DistributionError::ZeroStages);
                }
                check_positive_finite(*rate, "rate")
            }
            Self::ExpPolynomial { support, .. } | Self::General { support, .. } => {
                if !support.is_valid() {
                    return Err(DistributionError::InvalidBounds);
                }
                Ok(())
            }
        }
    }

    /// Return the canonical [`Interval`] support enclosure together with
    /// whether integer endpoint rounding introduced an over-approximation.
    pub fn support_enclosure(&self) -> Result<(Interval, ApproximationKind), DistributionError> {
        self.validate()?;
        match self {
            Self::Immediate { .. } => Ok((Interval::closed(0, 0), ApproximationKind::Exact)),
            Self::Exponential { .. } | Self::Erlang { .. } => Ok((
                Interval {
                    lower: 0,
                    lower_open: true,
                    upper: UpperBound::Infinity,
                },
                ApproximationKind::Exact,
            )),
            Self::Deterministic { delay } => {
                if delay.fract() == 0.0 {
                    let value = *delay as u64;
                    Ok((Interval::closed(value, value), ApproximationKind::Exact))
                } else {
                    Ok((
                        Interval::closed(delay.floor() as u64, delay.ceil() as u64),
                        ApproximationKind::OverApprox,
                    ))
                }
            }
            Self::Uniform { lo, hi } => {
                if lo.fract() == 0.0 && hi.fract() == 0.0 {
                    Ok((
                        Interval::closed(*lo as u64, *hi as u64),
                        ApproximationKind::Exact,
                    ))
                } else {
                    Ok((
                        Interval::closed(lo.floor() as u64, hi.ceil() as u64),
                        ApproximationKind::OverApprox,
                    ))
                }
            }
            Self::ExpPolynomial { support, .. } | Self::General { support, .. } => {
                Ok((*support, ApproximationKind::Exact))
            }
        }
    }

    /// Return the canonical [`Interval`] support enclosure of this distribution.
    pub fn support(&self) -> Result<Interval, DistributionError> {
        self.support_enclosure().map(|(interval, _)| interval)
    }
}

/// Transition-level timing and optional stochastic annotation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimingSpec {
    /// Static firing interval; defaults to `distribution.support()` when built
    /// via [`TimingSpec::from_distribution`].
    pub interval: Interval,
    /// Optional symbolic parametric firing interval (instantiated via `UniversalModel::instantiate`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param_interval: Option<ParamInterval>,
    /// Clock memory / stopwatch policy.
    #[serde(default)]
    pub policy: ClockPolicy,
    /// Whether the transition is urgent (TAPAAL urgent transition).
    #[serde(default)]
    pub urgent: bool,
    /// Optional stochastic firing distribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distribution: Option<Distribution>,
}

impl TimingSpec {
    /// Create a pure timed annotation with [`ClockPolicy::EnablingMemory`].
    pub fn interval(interval: Interval) -> Self {
        Self {
            interval,
            param_interval: None,
            policy: ClockPolicy::EnablingMemory,
            urgent: false,
            distribution: None,
        }
    }

    /// Create a timing annotation from a stochastic [`Distribution`], setting
    /// `interval` to its validated support enclosure and returning whether
    /// outer integer rounding occurred.
    pub fn from_distribution(
        distribution: Distribution,
    ) -> Result<(Self, ApproximationKind), DistributionError> {
        let (interval, approx) = distribution.support_enclosure()?;
        Ok((
            Self {
                interval,
                param_interval: None,
                policy: ClockPolicy::EnablingMemory,
                urgent: false,
                distribution: Some(distribution),
            },
            approx,
        ))
    }

    /// Attach a symbolic parametric firing interval.
    pub fn with_param_interval(mut self, interval: ParamInterval) -> Self {
        self.param_interval = Some(interval);
        self
    }

    /// Set the clock memory / stopwatch policy.
    pub fn with_policy(mut self, policy: ClockPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Set whether this transition is urgent.
    pub fn with_urgent(mut self, urgent: bool) -> Self {
        self.urgent = urgent;
        self
    }

    /// Validate the firing interval and optional stochastic distribution.
    pub fn validate(&self) -> Result<(), DistributionError> {
        if !self.interval.is_valid() {
            return Err(DistributionError::InvalidBounds);
        }
        if let Some(pi) = &self.param_interval
            && !pi.has_params()
            && pi.as_concrete().is_err()
        {
            return Err(DistributionError::InvalidBounds);
        }
        if let Some(distribution) = &self.distribution {
            distribution.validate()?;
        }
        Ok(())
    }

    /// Attach or replace the stochastic firing distribution without altering
    /// `interval`.
    pub fn with_distribution(mut self, distribution: Distribution) -> Self {
        self.distribution = Some(distribution);
        self
    }
}

impl crate::net::TransitionTiming<u64> for TimingSpec {
    #[inline]
    fn firing_interval(&self) -> Interval<u64> {
        self.interval
    }
}

impl crate::net::TransitionTiming<u64> for Option<TimingSpec> {
    #[inline]
    fn firing_interval(&self) -> Interval<u64> {
        self.as_ref()
            .map_or_else(|| Interval::unbounded(0), |ts| ts.interval)
    }
}

/// Arc-level age interval annotation (TAPAAL Timed-Arc Petri Nets).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArcTiming {
    /// Optional token age interval required by this arc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_interval: Option<Interval>,
}

impl ArcTiming {
    /// Create an arc timing annotation carrying `interval`.
    pub fn age(interval: Interval) -> Self {
        Self {
            age_interval: Some(interval),
        }
    }
}
