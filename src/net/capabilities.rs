//! Pure mathematical Petri-net capability traits.
//!
//! These traits expose optional node properties (capacity, priority, timing,
//! guards, state updaters) generically so analysis engines operate over any
//! [`NetSchema`](crate::net::NetSchema) without hardcoding concrete types.
//! Zero-sized `()` implements every trait as a no-op default.

use std::convert::Infallible;

use serde::{Deserialize, Serialize};

use super::time::Interval;

/// How a bounded place responds when a transition tries to push its token
/// count above `capacity` (or overflow `usize`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CapacityPolicy {
    /// Reject the firing if the destination would exceed its capacity or
    /// overflow `usize`.
    #[default]
    Reject,
    /// Clamp the resulting token count to `capacity` and let the firing
    /// succeed.
    Clamp,
}

/// Optional token capacity paired with an overflow [`CapacityPolicy`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BoundedCapacity {
    /// Optional token limit; `None` means unbounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    /// Policy applied when output or broadcast tokens would exceed `limit`.
    #[serde(default)]
    pub policy: CapacityPolicy,
}

impl BoundedCapacity {
    /// Create a capacity specification from an optional `limit` and `policy`.
    pub const fn new(limit: Option<usize>, policy: CapacityPolicy) -> Self {
        Self { limit, policy }
    }

    /// An unbounded place capacity.
    pub const fn unbounded() -> Self {
        Self {
            limit: None,
            policy: CapacityPolicy::Reject,
        }
    }

    /// A finite capacity that rejects overflowing firings.
    pub const fn reject(limit: usize) -> Self {
        Self {
            limit: Some(limit),
            policy: CapacityPolicy::Reject,
        }
    }

    /// A finite capacity that clamps overflowing token counts to `limit`.
    pub const fn clamp(limit: usize) -> Self {
        Self {
            limit: Some(limit),
            policy: CapacityPolicy::Clamp,
        }
    }
}

/// A place capacity attribute supplying an optional token bound and policy.
pub trait PlaceCapacity {
    /// The place's token capacity; `None` means unbounded.
    fn capacity(&self) -> Option<usize>;

    /// Policy applied when a firing would push the place above its capacity.
    fn capacity_policy(&self) -> CapacityPolicy {
        CapacityPolicy::Reject
    }
}

impl PlaceCapacity for () {
    #[inline]
    fn capacity(&self) -> Option<usize> {
        None
    }
}

impl PlaceCapacity for Option<usize> {
    #[inline]
    fn capacity(&self) -> Option<usize> {
        *self
    }
}

impl PlaceCapacity for BoundedCapacity {
    #[inline]
    fn capacity(&self) -> Option<usize> {
        self.limit
    }

    #[inline]
    fn capacity_policy(&self) -> CapacityPolicy {
        self.policy
    }
}

/// A transition attribute exposing an ordered static preemption priority.
pub trait TransitionPriority {
    type Priority: Ord;

    /// The transition's static priority (larger values preempt smaller values).
    fn priority(&self) -> Self::Priority;
}

impl TransitionPriority for () {
    type Priority = ();

    #[inline]
    fn priority(&self) {}
}

macro_rules! impl_int_priority {
    ($($t:ty),* $(,)?) => {
        $(
            impl TransitionPriority for $t {
                type Priority = $t;

                #[inline]
                fn priority(&self) -> $t {
                    *self
                }
            }
        )*
    };
}

impl_int_priority!(i32, u32, i64, u64, isize, usize);

impl TransitionPriority for Option<i32> {
    type Priority = Option<i32>;

    #[inline]
    fn priority(&self) -> Option<i32> {
        *self
    }
}

/// A transition attribute exposing a dense-time firing interval over `Time`.
pub trait TransitionTiming<Time = u64> {
    /// The static firing interval relative to enabling.
    fn firing_interval(&self) -> Interval<Time>;
}

impl TransitionTiming<u64> for () {
    #[inline]
    fn firing_interval(&self) -> Interval<u64> {
        Interval::unbounded(0)
    }
}

impl<T: Clone> TransitionTiming<T> for Interval<T> {
    #[inline]
    fn firing_interval(&self) -> Interval<T> {
        self.clone()
    }
}

impl TransitionTiming<u64> for Option<Interval<u64>> {
    #[inline]
    fn firing_interval(&self) -> Interval<u64> {
        self.unwrap_or_else(|| Interval::unbounded(0))
    }
}

/// Truth-value projection used by generic [`GuardPredicate`] implementations.
pub trait GuardVerdict: Copy {
    /// Whether the guard verdict allows transition firing.
    fn is_satisfied(self) -> bool;
}

impl GuardVerdict for bool {
    #[inline]
    fn is_satisfied(self) -> bool {
        self
    }
}

/// Generic guard predicate evaluated against context `Ctx`.
pub trait GuardPredicate<Ctx> {
    type Output;

    /// Evaluate this guard against `ctx`.
    fn evaluate(&self, ctx: &Ctx) -> Self::Output;
}

impl<Ctx> GuardPredicate<Ctx> for () {
    type Output = bool;

    #[inline]
    fn evaluate(&self, _ctx: &Ctx) -> bool {
        true
    }
}

impl<Ctx, G> GuardPredicate<Ctx> for Option<G>
where
    G: GuardPredicate<Ctx>,
    G::Output: GuardVerdict,
{
    type Output = bool;

    #[inline]
    fn evaluate(&self, ctx: &Ctx) -> bool {
        self.as_ref().is_none_or(|g| g.evaluate(ctx).is_satisfied())
    }
}

/// Closure-backed [`GuardPredicate`].
#[derive(Clone, Copy, Debug)]
pub struct FnGuard<F>(pub F);

impl<Ctx, O, F: Fn(&Ctx) -> O> GuardPredicate<Ctx> for FnGuard<F> {
    type Output = O;

    #[inline]
    fn evaluate(&self, ctx: &Ctx) -> O {
        (self.0)(ctx)
    }
}

/// Generic state-transition updater mutating context `Ctx`.
pub trait StateUpdater<Ctx> {
    type Error;

    /// Apply this update to `ctx`.
    fn apply(&self, ctx: &mut Ctx) -> Result<(), Self::Error>;
}

impl<Ctx> StateUpdater<Ctx> for () {
    type Error = Infallible;

    #[inline]
    fn apply(&self, _ctx: &mut Ctx) -> Result<(), Infallible> {
        Ok(())
    }
}

impl<Ctx, U: StateUpdater<Ctx>> StateUpdater<Ctx> for Option<U> {
    type Error = U::Error;

    #[inline]
    fn apply(&self, ctx: &mut Ctx) -> Result<(), U::Error> {
        match self {
            Some(updater) => updater.apply(ctx),
            None => Ok(()),
        }
    }
}

/// Closure-backed [`StateUpdater`].
#[derive(Clone, Copy, Debug)]
pub struct FnUpdater<F>(pub F);

impl<Ctx, E, F: Fn(&mut Ctx) -> Result<(), E>> StateUpdater<Ctx> for FnUpdater<F> {
    type Error = E;

    #[inline]
    fn apply(&self, ctx: &mut Ctx) -> Result<(), E> {
        (self.0)(ctx)
    }
}

/// Variable read/write footprint descriptor for guards, updaters, arc
/// inscriptions, or transition extensions (used by schema-generic POR).
///
/// Parameterized by variable identifier type `V` so zero-sized `()` satisfies
/// `VariableAccess<V>` for any custom identifier type without unification
/// conflicts.
pub trait VariableAccess<V = String> {
    /// Variables inspected/read by this component.
    fn read_vars(&self) -> Vec<V> {
        Vec::new()
    }

    /// Variables mutated, dropped, or havocked by this component.
    fn write_vars(&self) -> Vec<V> {
        Vec::new()
    }
}

impl<V> VariableAccess<V> for () {}

impl<V, T: VariableAccess<V>> VariableAccess<V> for Option<T> {
    fn read_vars(&self) -> Vec<V> {
        self.as_ref().map_or_else(Vec::new, VariableAccess::read_vars)
    }

    fn write_vars(&self) -> Vec<V> {
        self.as_ref().map_or_else(Vec::new, VariableAccess::write_vars)
    }
}
