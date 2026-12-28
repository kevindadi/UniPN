//! Dense-time DBM firing domains and generic state classes.
//!
//! A state class is `(S, D)` where `S` is a discrete/higher-order state (such
//! as [`Marking`] or [`HigherOrderState`](crate::universal::HigherOrderState))
//! and `D` is a canonical `FiringDomain<K>` backed by a difference bound
//! matrix over one clock per enabled instance key `K`.
//!
//! [`StateClass`] preserves the classical Merlin-Farber representation over
//! [`Marking`] and [`InstanceKey`], while [`TimedStateClass<S, K>`] reuses the
//! exact same DBM math for higher-order binding-level clocks.

use serde::{Deserialize, Serialize};

use crate::net::{Marking, TransitionId};
use crate::universal::interval::{Interval, UpperBound};

use super::dbm::{Bound, Dbm, Overflow};

/// A clock variable for plain/multi-server TPNs: one enabled instance of a transition.
///
/// The instance index is 0 under single-server semantics and the age rank
/// (0 = oldest) under multi-server semantics. Ordering is by `(transition,
/// instance)`, which is the canonical column order of a class's DBM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct InstanceKey {
    pub transition: TransitionId,
    pub instance: usize,
}

/// The DBM upper bound of an interval: `theta <= value` (or `< value`), or `+inf`.
pub(crate) fn upper_bound(interval: Interval) -> Result<Bound, Overflow> {
    match interval.upper {
        UpperBound::Finite { value, open } => Ok(Bound::Finite {
            value: i64::try_from(value).map_err(|_| Overflow)?,
            strict: open,
        }),
        UpperBound::Infinity => Ok(Bound::Infinity),
    }
}

/// The DBM lower bound of an interval: `theta >= lower` (or `> lower`), encoded
/// as `x_0 - theta <= -lower`.
pub(crate) fn lower_bound(interval: Interval) -> Result<Bound, Overflow> {
    let value = i64::try_from(interval.lower).map_err(|_| Overflow)?;
    Ok(Bound::Finite {
        value: -value,
        strict: interval.lower_open,
    })
}

/// Canonical DBM firing domain keyed by enabled instances `K`.
///
/// `zone` has one column per enabled instance plus the reference clock at
/// column `0`; `vars[i]` names the instance at column `i + 1`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FiringDomain<K> {
    pub(crate) zone: Dbm,
    pub(crate) vars: Vec<K>,
}

impl<K> FiringDomain<K> {
    /// Construct an initial canonical firing domain from `vars` and static intervals.
    pub(crate) fn initial(
        vars: Vec<K>,
        interval_of: impl Fn(&K) -> Interval,
    ) -> Result<Self, Overflow> {
        let mut zone = Dbm::new(1 + vars.len());
        for (i, key) in vars.iter().enumerate() {
            let interval = interval_of(key);
            let col = i + 1;
            zone.set(col, 0, upper_bound(interval)?);
            zone.set(0, col, lower_bound(interval)?);
        }
        zone.normalize()?;
        Ok(Self { zone, vars })
    }

    /// Enabled instances in canonical order.
    pub(crate) fn instances(&self) -> &[K] {
        &self.vars
    }

    /// The DBM column of `key` (1-based; column 0 is the reference clock).
    pub(crate) fn column_of(&self, key: &K) -> Option<usize>
    where
        K: PartialEq,
    {
        self.vars.iter().position(|k| k == key).map(|i| i + 1)
    }

    /// The firing interval of `key` relative to class entry, preserving open/closed endpoints.
    pub(crate) fn firing_interval(&self, key: &K) -> Option<Interval>
    where
        K: PartialEq,
    {
        let col = self.column_of(key)?;
        // x_0 - x_i <= c  means  x_i >= -c  (lower bound).
        let lower = match self.zone.get(0, col) {
            Bound::Finite { value, strict } => {
                let v = u64::try_from(value.checked_neg()?).ok()?;
                (v, strict)
            }
            Bound::Infinity => return None,
        };
        // x_i - x_0 <= c  means  x_i <= c  (upper bound).
        let upper = match self.zone.get(col, 0) {
            Bound::Finite { value, strict } => UpperBound::Finite {
                value: u64::try_from(value).ok()?,
                open: strict,
            },
            Bound::Infinity => UpperBound::Infinity,
        };
        Some(Interval {
            lower: lower.0,
            lower_open: lower.1,
            upper,
        })
    }

    /// Intersect this domain with `theta_key <= theta_u` for all other instances `u`.
    ///
    /// Returns `(fired_col, normalized_zone)` if `key` is firable.
    pub(crate) fn firable_zone(&self, key: &K) -> Option<(usize, Dbm)>
    where
        K: PartialEq,
    {
        let fired_col = self.column_of(key)?;
        let mut d_f = self.zone.clone();
        for (col, _) in self.vars.iter().enumerate() {
            let u_col = col + 1;
            if u_col == fired_col {
                continue;
            }
            let tighter = d_f.get(fired_col, u_col).min(Bound::le(0));
            d_f.set(fired_col, u_col, tighter);
        }
        d_f.normalize().ok()?;
        if d_f.has_negative_diagonal() {
            return None;
        }
        Some((fired_col, d_f))
    }

    /// Whether `key` can fire earliest from this domain.
    pub(crate) fn is_firable(&self, key: &K) -> bool
    where
        K: PartialEq,
    {
        self.firable_zone(key).is_some()
    }

    /// Advance the firing domain after firing `fired_col` inside `d_f`.
    ///
    /// `origins[i]` is `Some(old_col)` (1-based column in `d_f`) for surviving
    /// instances and `None` for newly enabled instances.
    pub(crate) fn advance(
        d_f: &Dbm,
        fired_col: usize,
        new_vars: Vec<K>,
        origins: &[Option<usize>],
        interval_of: impl Fn(&K) -> Interval,
    ) -> Option<Self> {
        debug_assert_eq!(new_vars.len(), origins.len());
        let mut zone = Dbm::new(1 + new_vars.len());
        for (i, u) in new_vars.iter().enumerate() {
            let new_col = i + 1;
            match origins[i] {
                Some(old_col) => {
                    // theta'_u = theta_u - theta_fired: differences between persistent
                    // instances are preserved, and bounds relative to the reference
                    // become bounds relative to theta_fired.
                    zone.set(new_col, 0, d_f.get(old_col, fired_col));
                    zone.set(0, new_col, d_f.get(fired_col, old_col));
                    for (j, &origin2) in origins.iter().enumerate() {
                        if let Some(old_col2) = origin2 {
                            zone.set(new_col, j + 1, d_f.get(old_col, old_col2));
                        }
                    }
                }
                None => {
                    // Newly enabled: the static interval, open/closed preserved.
                    let interval = interval_of(u);
                    zone.set(new_col, 0, upper_bound(interval).ok()?);
                    zone.set(0, new_col, lower_bound(interval).ok()?);
                }
            }
        }
        zone.normalize().ok()?;
        if zone.has_negative_diagonal() {
            return None;
        }
        Some(Self {
            zone,
            vars: new_vars,
        })
    }
}

/// Generic state class `(S, D)` pairing any discrete/higher-order state `S`
/// with a canonical DBM `FiringDomain` keyed by `K`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TimedStateClass<S, K = InstanceKey> {
    pub state: S,
    pub(crate) domain: FiringDomain<K>,
}

impl<S, K> TimedStateClass<S, K> {
    pub(crate) fn new(state: S, domain: FiringDomain<K>) -> Self {
        Self { state, domain }
    }

    /// Borrow the underlying untimed state.
    pub fn state(&self) -> &S {
        &self.state
    }

    /// The enabled instances, in canonical order.
    pub fn instances(&self) -> &[K] {
        self.domain.instances()
    }

    /// The firing interval of `key` relative to class entry, preserving open/closed endpoints.
    pub fn firing_interval(&self, key: &K) -> Option<Interval>
    where
        K: PartialEq,
    {
        self.domain.firing_interval(key)
    }
}

impl<S: AsRef<Marking<T>>, K, T> AsRef<Marking<T>> for TimedStateClass<S, K> {
    fn as_ref(&self) -> &Marking<T> {
        self.state.as_ref()
    }
}

impl<S: crate::net::CountMarkingView, K> crate::net::CountMarkingView for TimedStateClass<S, K> {
    fn num_places(&self) -> usize {
        self.state.num_places()
    }

    fn tokens_opt(&self, place: crate::net::PlaceId) -> Option<usize> {
        self.state.tokens_opt(place)
    }

    fn is_empty_at(&self, place: crate::net::PlaceId) -> bool {
        self.state.is_empty_at(place)
    }
}

/// A dense-time TPN state class `(M, D)`: a discrete [`Marking`] paired with
/// the canonical firing domain of its enabled [`InstanceKey`]s.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StateClass {
    pub marking: Marking,
    pub(crate) domain: FiringDomain<InstanceKey>,
}

impl StateClass {
    pub(crate) fn new(marking: Marking, domain: FiringDomain<InstanceKey>) -> Self {
        StateClass { marking, domain }
    }

    /// The enabled instances, in canonical `(transition, instance)` order.
    pub fn instances(&self) -> &[InstanceKey] {
        self.domain.instances()
    }

    /// The firing interval of `key` relative to the moment the class is
    /// entered, with open/closed endpoints preserved. `None` if `key` is not an
    /// enabled instance of this class.
    pub fn firing_interval(&self, key: InstanceKey) -> Option<Interval> {
        self.domain.firing_interval(&key)
    }
}

impl AsRef<Marking> for StateClass {
    fn as_ref(&self) -> &Marking {
        &self.marking
    }
}

impl crate::net::CountMarkingView for StateClass {
    fn num_places(&self) -> usize {
        self.marking.num_places()
    }

    fn tokens_opt(&self, place: crate::net::PlaceId) -> Option<usize> {
        self.marking.tokens_opt(place)
    }

    fn is_empty_at(&self, place: crate::net::PlaceId) -> bool {
        self.marking.is_empty_at(place)
    }
}
