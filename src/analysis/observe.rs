//! Zero-overhead step event observation traits for multi-formalism execution.
//!
//! [`StepObserver`] and [`ObservableTransitionSystem`] let any Petri-net
//! formalism emit structured step events (such as capacity clamping, binding
//! cutoffs, unknown-guard admissions, domain widening, DBM overflows, or
//! stochastic weights) without forcing callers that do not need diagnostics to
//! pay any runtime cost (`()` is a no-op observer).

use serde::{Deserialize, Serialize};

use crate::net::{PlaceId, TransitionId};

use super::TransitionSystem;

/// Callback sink receiving typed step events emitted during transition firing.
pub trait StepObserver<E> {
    /// Handle one emitted event.
    fn on_event(&mut self, event: E);
}

impl<E> StepObserver<E> for () {
    #[inline]
    fn on_event(&mut self, _event: E) {}
}

impl<E> StepObserver<E> for Vec<E> {
    #[inline]
    fn on_event(&mut self, event: E) {
        self.push(event);
    }
}

/// Event emitted when a firing clamps a finite-capacity place under
/// [`CapacityPolicy::Clamp`](crate::universal::CapacityPolicy::Clamp).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CapacityClampEvent {
    pub place: PlaceId,
    pub transition: TransitionId,
    pub pre_tokens: usize,
    pub added: usize,
    pub capacity: usize,
}

/// Unified diagnostic event covering discrete, higher-order, timed, and
/// stochastic transition firing side effects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StepDiagnostic {
    /// Output or broadcast tokens exceeded a clamped place's finite capacity.
    CapacityClamp(CapacityClampEvent),
    /// Binding enumeration hit `max_bindings_per_transition`.
    BindingCapHit { transition: TransitionId },
    /// A transition fired while its guard evaluated to `GuardResult::Unknown`.
    UnknownGuardAdmitted { transition: TransitionId },
    /// An out-of-domain variable update was widened to `DataVal::Unknown`.
    DomainWidened {
        transition: TransitionId,
        var: String,
    },
    /// A dense-time DBM zone operation overflowed `i64`.
    TimedOverflow { transition: TransitionId },
    /// A stochastic transition carried an explicit firing weight or rate.
    StochasticWeight {
        transition: TransitionId,
        weight: f64,
    },
}

/// Extension of [`TransitionSystem`] emitting typed step events to an observer.
pub trait ObservableTransitionSystem: TransitionSystem {
    /// Event type reported while executing one step.
    type Event;

    /// Execute `action` from `state`, reporting any events to `observer`.
    fn fire_observed<O: StepObserver<Self::Event>>(
        &self,
        state: &Self::State,
        action: &Self::Action,
        observer: &mut O,
    ) -> Option<Self::State>;
}
