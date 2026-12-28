//! Schema-generic structural firing primitives, two-phase atomic firing,
//! blanket [`Semantics`] / [`ObservableTransitionSystem`] implementations,
//! [`StatefulNet`], and [`PriorityView`].
//!
//! Callers executing extended arcs follow the canonical two-phase atomic firing
//! order: Phase 1 removes `Input` tokens, captures and clears `Broadcast`
//! sources, and applies `Reset`; Phase 2 produces `Output` tokens and delivers
//! captured `Broadcast` moves.

use std::fmt;
use std::hash::Hash;
use std::marker::PhantomData;

use crate::analysis::{
    CapacityClampEvent, NetLike, ObservableTransitionSystem, Semantics, StepObserver,
};
use crate::net::{
    ArcDir, CapacityPolicy, GuardPredicate, GuardVerdict, Marking, Net, NetSchema, PlaceCapacity,
    PlaceId, State, StateUpdater, TransitionId, TransitionPriority,
};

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

fn slot_value<S: NetSchema>(
    scratch: &mut Vec<(PlaceId, usize)>,
    marking: &Marking,
    net: &Net<S>,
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

impl<S: NetSchema> Net<S> {
    /// The aggregate input weight on `place -> transition` (0 if no arc).
    pub fn input_weight(&self, place: PlaceId, transition: TransitionId) -> usize {
        self.directed_weight(place, transition, ArcDir::Input)
    }

    /// The aggregate output weight on `transition -> place` (0 if no arc).
    pub fn output_weight(&self, place: PlaceId, transition: TransitionId) -> usize {
        self.directed_weight(place, transition, ArcDir::Output)
    }

    fn directed_weight(
        &self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
    ) -> usize {
        self.arcs_of(transition, direction)
            .filter(|a| a.place == place)
            .map(|a| a.weight)
            .sum()
    }

    /// Structural enabling: every read arc is satisfied, no inhibitor arc
    /// blocks, and the marking covers the aggregated input demand.
    pub fn structurally_enabled(&self, marking: &Marking, transition: TransitionId) -> bool {
        if self
            .input_demand(transition)
            .iter()
            .any(|&(place, count)| marking.tokens(place) < count)
        {
            return false;
        }
        self.arcs_for(transition).all(|arc| match arc.direction {
            ArcDir::Read => marking.tokens(arc.place) >= arc.weight,
            ArcDir::Inhibitor => marking.tokens(arc.place) < arc.weight,
            ArcDir::Input | ArcDir::Output | ArcDir::Reset | ArcDir::Broadcast { .. } => true,
        })
    }

    /// Consume the input tokens of `transition` (saturating at zero).
    pub fn consume_inputs(&self, marking: &mut Marking, transition: TransitionId) {
        for arc in self.arcs_of(transition, ArcDir::Input) {
            let current = marking.tokens(arc.place);
            marking.set(arc.place, current.saturating_sub(arc.weight));
        }
    }

    /// Empty every place reached by a reset arc of `transition`.
    pub fn apply_resets(&self, marking: &mut Marking, transition: TransitionId) {
        for arc in self.arcs_of(transition, ArcDir::Reset) {
            marking.set(arc.place, 0);
        }
    }
}

impl<S: NetSchema> Net<S>
where
    S::Capacity: PlaceCapacity,
{
    /// The capacity of `place`; `None` means unbounded or unknown place.
    pub fn capacity_of(&self, place: PlaceId) -> Option<usize> {
        self.place(place).and_then(|p| p.capacity.capacity())
    }

    /// The overflow policy of `place` (defaults to [`CapacityPolicy::Reject`] for unknown ids).
    pub fn capacity_policy_of(&self, place: PlaceId) -> CapacityPolicy {
        self.place(place)
            .map_or(CapacityPolicy::Reject, |p| p.capacity.capacity_policy())
    }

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
            target.is_some_and(|p| self.capacity_policy_of(p) == CapacityPolicy::Reject)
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
            let capacity = self.capacity_of(arc.place);
            let policy = self.capacity_policy_of(arc.place);
            let current = slot_value(&mut scratch, marking, self, transition, arc.place);
            let Some(updated) = add_with_policy(current, arc.weight, capacity, policy) else {
                return false;
            };
            set_slot(&mut scratch, marking, arc.place, updated);
        }
        for (to, count) in moves {
            let capacity = self.capacity_of(to);
            let policy = self.capacity_policy_of(to);
            let current = slot_value(&mut scratch, marking, self, transition, to);
            let Some(updated) = add_with_policy(current, count, capacity, policy) else {
                return false;
            };
            set_slot(&mut scratch, marking, to, updated);
        }

        true
    }

    /// Fire an enabled transition following the canonical two-phase atomic
    /// rule, emitting [`CapacityClampEvent`]s when [`CapacityPolicy::Clamp`]
    /// truncates an overflowing production.
    pub fn fire_discrete_observed<O: StepObserver<CapacityClampEvent>>(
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
            let capacity = self.capacity_of(arc.place);
            let policy = self.capacity_policy_of(arc.place);
            let current = next.tokens(arc.place);
            let updated = add_with_policy(current, arc.weight, capacity, policy)?;
            if policy == CapacityPolicy::Clamp
                && let Some(cap) = capacity
                && current.saturating_add(arc.weight) > cap
            {
                observer.on_event(CapacityClampEvent {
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
            let capacity = self.capacity_of(to);
            let policy = self.capacity_policy_of(to);
            let current = next.tokens(to);
            let updated = add_with_policy(current, count, capacity, policy)?;
            if policy == CapacityPolicy::Clamp
                && let Some(cap) = capacity
                && current.saturating_add(count) > cap
            {
                observer.on_event(CapacityClampEvent {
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

    /// Atomically move all tokens currently in each broadcast arc's source place
    /// into its destination `to` (`0` tokens = no-op), clamping to capacity.
    pub fn apply_broadcasts_clamped(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Vec<PlaceId> {
        let mut moves: Vec<(PlaceId, PlaceId, usize)> = Vec::new();
        for arc in self.arcs_for(transition) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let count = marking.tokens(arc.place);
                if count > 0 {
                    marking.set(arc.place, 0);
                    moves.push((arc.place, to, count));
                }
            }
        }
        let mut clamped = Vec::new();
        for (_, to, count) in moves {
            let produced = marking.tokens(to).saturating_add(count);
            match self.capacity_of(to) {
                Some(cap) if produced > cap => {
                    clamped.push(to);
                    marking.set(to, cap);
                }
                _ => {
                    marking.set(to, produced);
                }
            }
        }
        clamped
    }

    /// Atomically move all tokens currently in each broadcast arc's source place
    /// into its destination `to` (`0` tokens = no-op), rejecting if `to` would
    /// exceed its capacity.
    pub fn apply_broadcasts_bounded(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Option<()> {
        let mut moves: Vec<(PlaceId, usize)> = Vec::new();
        for arc in self.arcs_for(transition) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let count = marking.tokens(arc.place);
                if count > 0 {
                    marking.set(arc.place, 0);
                    moves.push((to, count));
                }
            }
        }
        for (to, count) in moves {
            let produced = marking.tokens(to).checked_add(count)?;
            if self.capacity_of(to).is_some_and(|cap| produced > cap) {
                return None;
            }
            marking.set(to, produced);
        }
        Some(())
    }

    /// Produce the output tokens of `transition`, clamping any place that would
    /// exceed its capacity and returning the clamped place ids.
    pub fn produce_outputs_clamped(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Vec<PlaceId> {
        let mut clamped = Vec::new();
        for arc in self.arcs_of(transition, ArcDir::Output) {
            let produced = marking.tokens(arc.place).saturating_add(arc.weight);
            match self.capacity_of(arc.place) {
                Some(cap) if produced > cap => {
                    clamped.push(arc.place);
                    marking.set(arc.place, cap);
                }
                _ => {
                    marking.set(arc.place, produced);
                }
            }
        }
        clamped
    }

    /// Produce the output tokens of `transition`, rejecting the firing if any
    /// place would exceed its capacity.
    pub fn produce_outputs_bounded(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Option<()> {
        for arc in self.arcs_of(transition, ArcDir::Output) {
            let produced = marking.tokens(arc.place).checked_add(arc.weight)?;
            if self
                .capacity_of(arc.place)
                .is_some_and(|cap| produced > cap)
            {
                return None;
            }
            marking.set(arc.place, produced);
        }
        Some(())
    }
}

/// Blanket discrete firing semantics for any schema whose token slot is `usize`
/// and whose capacity, guard, and updater implement the corresponding core traits.
impl<S> Semantics for Net<S>
where
    S: NetSchema<Token = usize>,
    S::Capacity: PlaceCapacity,
    S::Guard: GuardPredicate<Marking>,
    <S::Guard as GuardPredicate<Marking>>::Output: GuardVerdict,
    S::Update: StateUpdater<Marking>,
{
    type State = Marking;

    fn can_fire(&self, state: &Self::State, transition: TransitionId) -> bool {
        let Some(tr) = self.transition(transition) else {
            return false;
        };
        self.structurally_enabled(state, transition)
            && self.capacity_allows(state, transition)
            && tr.guard.evaluate(state).is_satisfied()
    }

    fn fire_enabled(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        let tr = self.transition(transition)?;
        let mut next = self.fire_discrete_observed(state, transition, &mut ())?;
        tr.update.apply(&mut next).ok()?;
        Some(next)
    }
}

impl<S> ObservableTransitionSystem for Net<S>
where
    S: NetSchema<Token = usize>,
    S::Capacity: PlaceCapacity,
    S::Guard: GuardPredicate<Marking>,
    <S::Guard as GuardPredicate<Marking>>::Output: GuardVerdict,
    S::Update: StateUpdater<Marking>,
{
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
        let tr = self.transition(*action)?;
        let mut next = self.fire_discrete_observed(state, *action, observer)?;
        tr.update.apply(&mut next).ok()?;
        Some(next)
    }
}

/// Adapter executing a discrete [`Net<S>`] over [`State<E, usize>`], evaluating
/// each transition's `guard` and `update` against the combined marking + extra state.
pub struct StatefulNet<'a, S: NetSchema, E> {
    net: &'a Net<S>,
    _marker: PhantomData<fn() -> E>,
}

impl<'a, S: NetSchema, E> Clone for StatefulNet<'a, S, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, S: NetSchema, E> Copy for StatefulNet<'a, S, E> {}

impl<'a, S: NetSchema, E> fmt::Debug for StatefulNet<'a, S, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatefulNet")
            .field("places", &self.net.num_places())
            .field("transitions", &self.net.num_transitions())
            .finish()
    }
}

impl<'a, S: NetSchema, E> StatefulNet<'a, S, E> {
    /// Wrap `net` so its guards and updaters execute over [`State<E, usize>`].
    pub fn new(net: &'a Net<S>) -> Self {
        Self {
            net,
            _marker: PhantomData,
        }
    }

    /// Borrow the underlying net.
    pub fn net(&self) -> &'a Net<S> {
        self.net
    }

    fn can_fire_state(&self, state: &State<E, usize>, transition: TransitionId) -> bool
    where
        S::Capacity: PlaceCapacity,
        S::Guard: GuardPredicate<State<E, usize>>,
        <S::Guard as GuardPredicate<State<E, usize>>>::Output: GuardVerdict,
    {
        let Some(tr) = self.net.transition(transition) else {
            return false;
        };
        self.net.structurally_enabled(&state.marking, transition)
            && self.net.capacity_allows(&state.marking, transition)
            && tr.guard.evaluate(state).is_satisfied()
    }

    fn fire_state_observed<O: StepObserver<CapacityClampEvent>>(
        &self,
        state: &State<E, usize>,
        transition: TransitionId,
        observer: &mut O,
    ) -> Option<State<E, usize>>
    where
        E: Clone,
        S::Capacity: PlaceCapacity,
        S::Update: StateUpdater<State<E, usize>>,
    {
        let tr = self.net.transition(transition)?;
        let next_marking = self
            .net
            .fire_discrete_observed(&state.marking, transition, observer)?;
        let mut next = State::new(next_marking, state.extra.clone());
        tr.update.apply(&mut next).ok()?;
        Some(next)
    }
}

impl<S, E> NetLike for StatefulNet<'_, S, E>
where
    S: NetSchema,
    E: Clone + Eq + Hash,
    S::Capacity: PlaceCapacity,
    S::Guard: GuardPredicate<State<E, usize>>,
    <S::Guard as GuardPredicate<State<E, usize>>>::Output: GuardVerdict,
    S::Update: StateUpdater<State<E, usize>>,
{
    type State = State<E, usize>;

    fn num_places(&self) -> usize {
        self.net.num_places()
    }

    fn num_transitions(&self) -> usize {
        self.net.num_transitions()
    }

    fn enabled(&self, state: &Self::State) -> Vec<TransitionId> {
        self.net
            .transitions
            .iter()
            .filter(|t| self.can_fire_state(state, t.id))
            .map(|t| t.id)
            .collect()
    }

    fn fire(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        if !self.can_fire_state(state, transition) {
            return None;
        }
        self.fire_state_observed(state, transition, &mut ())
    }

    fn successor(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        debug_assert!(
            self.can_fire_state(state, transition),
            "StatefulNet::successor() called with a transition that is not enabled"
        );
        self.fire_state_observed(state, transition, &mut ())
    }
}

impl<S, E> ObservableTransitionSystem for StatefulNet<'_, S, E>
where
    S: NetSchema,
    E: Clone + Eq + Hash,
    S::Capacity: PlaceCapacity,
    S::Guard: GuardPredicate<State<E, usize>>,
    <S::Guard as GuardPredicate<State<E, usize>>>::Output: GuardVerdict,
    S::Update: StateUpdater<State<E, usize>>,
{
    type Event = CapacityClampEvent;

    fn fire_observed<O: StepObserver<Self::Event>>(
        &self,
        state: &Self::State,
        action: &Self::Action,
        observer: &mut O,
    ) -> Option<Self::State> {
        if !self.can_fire_state(state, *action) {
            return None;
        }
        self.fire_state_observed(state, *action, observer)
    }
}

/// A [`NetLike`] wrapper over any [`Net<S>`] enforcing static transition
/// preemption priorities via [`TransitionPriority`].
///
/// Only transitions enabled under `Net<S>: Semantics` tying for the maximum
/// `priority` in the current state are enabled under this view.
pub struct PriorityView<'a, S: NetSchema>(&'a Net<S>);

impl<'a, S: NetSchema> Clone for PriorityView<'a, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, S: NetSchema> Copy for PriorityView<'a, S> {}

impl<'a, S: NetSchema> fmt::Debug for PriorityView<'a, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PriorityView")
            .field("places", &self.0.num_places())
            .field("transitions", &self.0.num_transitions())
            .finish()
    }
}

impl<S: NetSchema> Net<S>
where
    S::Priority: TransitionPriority,
    Self: Semantics,
{
    /// Borrow this net through its static-priority preemption view.
    pub fn with_priority(&self) -> PriorityView<'_, S> {
        PriorityView(self)
    }

    /// Return the enabled transitions tying for the highest static priority
    /// in `state`.
    pub fn enabled_with_priority(
        &self,
        state: &<Self as Semantics>::State,
    ) -> Vec<TransitionId> {
        let mut best_priority: Option<<S::Priority as TransitionPriority>::Priority> = None;
        let mut enabled = Vec::new();

        for transition in &self.transitions {
            if !self.can_fire(state, transition.id) {
                continue;
            }
            let prio = transition.priority.priority();
            match &best_priority {
                None => {
                    best_priority = Some(prio);
                    enabled.push(transition.id);
                }
                Some(best) if prio > *best => {
                    best_priority = Some(prio);
                    enabled.clear();
                    enabled.push(transition.id);
                }
                Some(best) if prio == *best => {
                    enabled.push(transition.id);
                }
                Some(_) => {}
            }
        }

        enabled
    }
}

impl<S: NetSchema> NetLike for PriorityView<'_, S>
where
    S::Priority: TransitionPriority,
    Net<S>: Semantics,
{
    type State = <Net<S> as Semantics>::State;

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
