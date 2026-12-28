//! Discrete LPN firing semantics and core trait implementations for [`UniversalNet`].
//!
//! Implementing [`PlaceCapacity`], [`PlaceRole`], [`TransitionRole`], [`Labeled`],
//! and [`Semantics`] unlocks UniPN's generic reachability explorer, deadlock
//! classifier, invariant solver, CTL/LTL model checkers, and stuttering
//! refinement checker directly on [`UniversalNet`].
//!
//! Static preemption priorities are exposed via [`PriorityView`] so plain
//! [`Semantics`] stays linear per transition instead of scanning all
//! transitions on every enabling query.

use crate::analysis::{AnalysisConfig, NetLike, ReachabilityGraph, Semantics, explore};
use crate::net::{
    ArcDir, ControlSub, Labeled, Marking, PlaceCapacity, PlaceId, PlaceRole, TransitionId,
    TransitionRole,
};

use super::lpn::{
    CapacityPolicy, PlaceRoleTag, UniversalModel, UniversalNet, UniversalPlace, UniversalTransition,
};

impl<PL> PlaceCapacity for UniversalPlace<PL> {
    fn capacity(&self) -> Option<usize> {
        self.capacity
    }
}

impl<PL> PlaceRole for UniversalPlace<PL> {
    fn is_resource(&self) -> bool {
        matches!(self.role, PlaceRoleTag::Resource)
    }

    fn is_terminal(&self) -> bool {
        matches!(self.role, PlaceRoleTag::Control(ControlSub::FunctionEnd))
    }

    fn is_explicit_non_terminal(&self) -> bool {
        matches!(
            self.role,
            PlaceRoleTag::Control(ControlSub::BasicBlock | ControlSub::FunctionStart)
        )
    }
}

impl<TL> TransitionRole for UniversalTransition<TL> {
    fn is_acquire(&self) -> bool {
        self.role.acquire
    }

    fn is_release(&self) -> bool {
        self.role.release
    }

    fn is_thread_spawn(&self) -> bool {
        self.role.thread_spawn
    }

    fn is_thread_join(&self) -> bool {
        self.role.thread_join
    }

    fn is_atomic(&self) -> bool {
        self.role.atomic
    }

    fn is_unsafe_access(&self) -> bool {
        self.role.unsafe_access
    }

    fn is_blocking_wait(&self) -> bool {
        self.role.blocking_wait
    }
}

impl<PL> Labeled for UniversalPlace<PL> {
    type Label = PL;

    fn label(&self) -> &PL {
        &self.label
    }
}

impl<TL> Labeled for UniversalTransition<TL> {
    type Label = TL;

    fn label(&self) -> &TL {
        &self.label
    }
}

fn add_with_policy(
    current: usize,
    delta: usize,
    capacity: Option<usize>,
    policy: CapacityPolicy,
) -> Option<usize> {
    match policy {
        CapacityPolicy::Clamp => {
            let produced = current.saturating_add(delta);
            Some(match capacity {
                Some(cap) if produced > cap => cap,
                _ => produced,
            })
        }
        CapacityPolicy::Reject => {
            let produced = current.checked_add(delta)?;
            if capacity.is_some_and(|cap| produced > cap) {
                None
            } else {
                Some(produced)
            }
        }
    }
}

fn slot_value<PL, TL>(
    scratch: &mut Vec<(PlaceId, usize)>,
    marking: &Marking,
    net: &UniversalNet<PL, TL>,
    transition: TransitionId,
    place: PlaceId,
) -> usize {
    if let Some(&(_, value)) = scratch.iter().find(|&&(p, _)| p == place) {
        return value;
    }
    let initial = marking
        .tokens(place)
        .saturating_sub(net.input_weight(place, transition));
    scratch.push((place, initial));
    initial
}

fn set_slot(scratch: &mut [(PlaceId, usize)], marking: &Marking, place: PlaceId, value: usize) {
    if place.index() >= marking.len() {
        return;
    }
    if let Some((_, slot)) = scratch.iter_mut().find(|(p, _)| *p == place) {
        *slot = value;
    }
}

impl<PL, TL> UniversalNet<PL, TL> {
    /// Whether firing `transition` from `marking` satisfies every destination
    /// place's capacity policy and avoids `usize` overflow.
    ///
    /// Returns `true` without allocating when all output and broadcast targets
    /// use [`CapacityPolicy::Clamp`].
    pub fn capacity_allows(&self, marking: &Marking, transition: TransitionId) -> bool {
        let has_reject_target = self.arcs_for(transition).any(|arc| {
            let target = match arc.direction {
                ArcDir::Output => Some(arc.place),
                ArcDir::Broadcast { to } => Some(to),
                _ => None,
            };
            target.is_some_and(|p| {
                self.place(p)
                    .map_or(CapacityPolicy::Reject, |pl| pl.kind.capacity_policy)
                    == CapacityPolicy::Reject
            })
        });
        if !has_reject_target {
            return true;
        }

        // Phase 1 (pre-removals): Input -> capture/zero Broadcast sources -> Reset.
        let mut scratch: Vec<(PlaceId, usize)> = Vec::new();
        let mut moves: Vec<(PlaceId, usize)> = Vec::new();
        for arc in self.arcs_for(transition) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let count = slot_value(&mut scratch, marking, self, transition, arc.place);
                set_slot(&mut scratch, marking, arc.place, 0);
                if count > 0 {
                    moves.push((to, count));
                }
            }
        }
        for arc in self.arcs_of(transition, ArcDir::Reset) {
            let _ = slot_value(&mut scratch, marking, self, transition, arc.place);
            set_slot(&mut scratch, marking, arc.place, 0);
        }

        // Phase 2 (post-productions): Output -> Broadcast delivery.
        for arc in self.arcs_of(transition, ArcDir::Output) {
            let (capacity, policy) = self.place(arc.place).map_or(
                (None, CapacityPolicy::Reject),
                |p| (p.kind.capacity, p.kind.capacity_policy),
            );
            let current = slot_value(&mut scratch, marking, self, transition, arc.place);
            let Some(updated) = add_with_policy(current, arc.weight, capacity, policy) else {
                return false;
            };
            set_slot(&mut scratch, marking, arc.place, updated);
        }
        for (to, count) in moves {
            let (capacity, policy) = self.place(to).map_or(
                (None, CapacityPolicy::Reject),
                |p| (p.kind.capacity, p.kind.capacity_policy),
            );
            let current = slot_value(&mut scratch, marking, self, transition, to);
            let Some(updated) = add_with_policy(current, count, capacity, policy) else {
                return false;
            };
            set_slot(&mut scratch, marking, to, updated);
        }

        true
    }
}

impl<PL, TL> UniversalNet<PL, TL> {
    /// Fire an enabled transition following UniPN's canonical two-phase atomic
    /// rule, reporting any [`CapacityPolicy::Clamp`] overflows to `observer`.
    pub fn fire_enabled_observed<
        O: crate::analysis::StepObserver<crate::analysis::CapacityClampEvent>,
    >(
        &self,
        state: &Marking,
        transition: TransitionId,
        observer: &mut O,
    ) -> Option<Marking> {
        let mut next = state.clone();
        // Phase 1 (pre-removals): Input -> capture/zero Broadcast sources -> Reset.
        self.consume_inputs(&mut next, transition);

        let mut moves: Vec<(PlaceId, usize)> = Vec::new();
        for arc in self.arcs_for(transition) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let count = next.tokens(arc.place);
                if count > 0 {
                    next.set(arc.place, 0);
                    moves.push((to, count));
                }
            }
        }
        self.apply_resets(&mut next, transition);

        // Phase 2 (post-productions): Output -> Broadcast delivery.
        for arc in self.arcs_of(transition, ArcDir::Output) {
            let (capacity, policy) = self.place(arc.place).map_or(
                (None, CapacityPolicy::Reject),
                |p| (p.kind.capacity, p.kind.capacity_policy),
            );
            let current = next.tokens(arc.place);
            let updated = add_with_policy(current, arc.weight, capacity, policy)?;
            if policy == CapacityPolicy::Clamp
                && let Some(cap) = capacity
                && current.saturating_add(arc.weight) > cap
            {
                observer.on_event(crate::analysis::CapacityClampEvent {
                    place: arc.place,
                    transition,
                    pre_tokens: current,
                    added: arc.weight,
                    capacity: cap,
                });
            }
            next.set(arc.place, updated);
        }
        for (to, count) in moves {
            let (capacity, policy) = self.place(to).map_or(
                (None, CapacityPolicy::Reject),
                |p| (p.kind.capacity, p.kind.capacity_policy),
            );
            let current = next.tokens(to);
            let updated = add_with_policy(current, count, capacity, policy)?;
            if policy == CapacityPolicy::Clamp
                && let Some(cap) = capacity
                && current.saturating_add(count) > cap
            {
                observer.on_event(crate::analysis::CapacityClampEvent {
                    place: to,
                    transition,
                    pre_tokens: current,
                    added: count,
                    capacity: cap,
                });
            }
            next.set(to, updated);
        }

        Some(next)
    }
}

impl<PL, TL> Semantics for UniversalNet<PL, TL> {
    type State = Marking;

    fn can_fire(&self, state: &Self::State, transition: TransitionId) -> bool {
        self.structurally_enabled(state, transition) && self.capacity_allows(state, transition)
    }

    fn fire_enabled(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        self.fire_enabled_observed(state, transition, &mut ())
    }
}

impl<PL, TL> crate::analysis::ObservableTransitionSystem for UniversalNet<PL, TL> {
    type Event = crate::analysis::CapacityClampEvent;

    fn fire_observed<O: crate::analysis::StepObserver<Self::Event>>(
        &self,
        state: &Self::State,
        action: &Self::Action,
        observer: &mut O,
    ) -> Option<Self::State> {
        if !self.can_fire(state, *action) {
            return None;
        }
        self.fire_enabled_observed(state, *action, observer)
    }
}

/// A [`NetLike`] wrapper over [`UniversalNet`] enforcing static transition
/// preemption priorities.
///
/// Only structurally enabled transitions tying for the maximum `priority` in
/// the current marking are enabled under this view.
#[derive(Clone, Copy, Debug)]
pub struct PriorityView<'a, PL = String, TL = String>(&'a UniversalNet<PL, TL>);

impl<PL, TL> UniversalNet<PL, TL> {
    /// Borrow this net through its static-priority firing view.
    pub fn with_priority(&self) -> PriorityView<'_, PL, TL> {
        PriorityView(self)
    }

    /// Return the enabled transitions tying for the highest static `priority`
    /// in `marking`, excluding transitions blocked by capacity policies.
    pub fn enabled_with_priority(&self, marking: &Marking) -> Vec<TransitionId> {
        let mut best_priority: Option<i32> = None;
        let mut enabled = Vec::new();

        for transition in &self.transitions {
            if !self.can_fire(marking, transition.id) {
                continue;
            }
            let prio = transition.kind.priority;
            match best_priority {
                None => {
                    best_priority = Some(prio);
                    enabled.push(transition.id);
                }
                Some(best) if prio > best => {
                    best_priority = Some(prio);
                    enabled.clear();
                    enabled.push(transition.id);
                }
                Some(best) if prio == best => {
                    enabled.push(transition.id);
                }
                Some(_) => {}
            }
        }

        enabled
    }
}

impl<PL, TL> NetLike for PriorityView<'_, PL, TL> {
    type State = Marking;

    fn num_places(&self) -> usize {
        self.0.num_places()
    }

    fn num_transitions(&self) -> usize {
        self.0.num_transitions()
    }

    fn enabled(&self, state: &Self::State) -> Vec<TransitionId> {
        self.0.enabled_with_priority(state)
    }

    fn fire(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        if !self.enabled(state).contains(&transition) {
            return None;
        }
        self.0.fire_enabled(state, transition)
    }

    fn successor(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        debug_assert!(
            self.enabled(state).contains(&transition),
            "PriorityView::successor() called with a transition that is not priority-enabled"
        );
        self.0.fire_enabled(state, transition)
    }
}

impl<PL, TL> UniversalModel<PL, TL> {
    /// Explore the discrete LPN state space of this model, automatically using
    /// [`PriorityView`] when the active profile includes `Priority`.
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
