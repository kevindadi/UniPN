//! Discrete LPN firing semantics for [`UniversalNet`].
//!
//! [`UniversalNet`] stores `TokenInit` in its schema, so this explicit
//! [`Semantics`] and [`ObservableTransitionSystem`] implementation delegates
//! directly to Layer 0's shared two-phase firing engine over discrete
//! `Marking<usize>`. Static preemption priorities are provided uniformly by
//! [`crate::net::PriorityView`].

use crate::analysis::{
    AnalysisConfig, CapacityClampEvent, ObservableTransitionSystem, ReachabilityGraph, Semantics,
    StepObserver, explore,
};
use crate::net::{Marking, TransitionId};

use super::lpn::{UniversalModel, UniversalNet};

impl<PL, TL, PE, TE, AE> UniversalNet<PL, TL, PE, TE, AE> {
    /// Fire an enabled transition following UniPN's canonical two-phase atomic
    /// rule, reporting any [`CapacityPolicy::Clamp`](crate::net::CapacityPolicy::Clamp)
    /// overflows to `observer`.
    pub fn fire_enabled_observed<O: StepObserver<CapacityClampEvent>>(
        &self,
        state: &Marking,
        transition: TransitionId,
        observer: &mut O,
    ) -> Option<Marking> {
        self.fire_discrete_observed(state, transition, observer)
    }
}

impl<PL, TL, PE, TE, AE> Semantics for UniversalNet<PL, TL, PE, TE, AE> {
    type State = Marking;

    fn can_fire(&self, state: &Self::State, transition: TransitionId) -> bool {
        self.structurally_enabled(state, transition) && self.capacity_allows(state, transition)
    }

    fn fire_enabled(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        self.fire_discrete_observed(state, transition, &mut ())
    }
}

impl<PL, TL, PE, TE, AE> ObservableTransitionSystem for UniversalNet<PL, TL, PE, TE, AE> {
    type Event = CapacityClampEvent;

    fn fire_observed<O: StepObserver<Self::Event>>(
        &self,
        state: &Self::State,
        action: &Self::Action,
        observer: &mut O,
    ) -> Option<Self::State> {
        if !self.can_fire(state, *action) {
            return None;
        }
        self.fire_discrete_observed(state, *action, observer)
    }
}

impl<PL, TL, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Explore the discrete LPN state space of this model, automatically using
    /// [`crate::net::PriorityView`] when the active profile includes `Priority`.
    ///
    /// Non-LPN profile dimensions (`Time`, `ArcTime`, `Stochastic`, `Color`,
    /// `Data`) are ignored during discrete LPN exploration. Call
    /// [`UniversalModel::forget_to_lpn`] first if an explicit
    /// [`DegradationReport`](super::profile::DegradationReport) is required.
    pub fn explore_lpn(&self, config: &AnalysisConfig) -> ReachabilityGraph<Marking> {
        let initial = self
            .initial_count_marking()
            .unwrap_or_else(|| Marking::new(vec![0; self.net.num_places()]));
        if self.profiles.has_priority() {
            explore(&self.net.with_priority(), initial, config)
        } else {
            explore(&self.net, initial, config)
        }
    }
}
