//! Generic construction: a [`Net<S>`] plus its initial marking and optional
//! `extra` state accumulated with aligned place indices.

use std::fmt;

use crate::net::{ArcDir, Marking, Net, NetSchema, Place, PlaceId, State, Transition, TransitionId};

/// A schema-generic net and its initial marking under construction, plus an
/// optional `extra` payload (`()` when the marking is the whole initial state).
pub struct NetBuilder<S: NetSchema = super::schema::PtSchema, E = ()> {
    net: Net<S>,
    marking: Vec<S::Token>,
    extra: E,
}

impl<S: NetSchema, E: Clone> Clone for NetBuilder<S, E>
where
    Net<S>: Clone,
    S::Token: Clone,
{
    fn clone(&self) -> Self {
        Self {
            net: self.net.clone(),
            marking: self.marking.clone(),
            extra: self.extra.clone(),
        }
    }
}

impl<S: NetSchema, E: fmt::Debug> fmt::Debug for NetBuilder<S, E>
where
    Net<S>: fmt::Debug,
    S::Token: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetBuilder")
            .field("net", &self.net)
            .field("marking", &self.marking)
            .field("extra", &self.extra)
            .finish()
    }
}

impl<S: NetSchema, E: PartialEq> PartialEq for NetBuilder<S, E>
where
    Net<S>: PartialEq,
    S::Token: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.net == other.net && self.marking == other.marking && self.extra == other.extra
    }
}

impl<S: NetSchema, E: Default> Default for NetBuilder<S, E> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: NetSchema, E: Default> NetBuilder<S, E> {
    /// Create an empty builder with default `extra`.
    pub fn new() -> Self {
        Self {
            net: Net::new(),
            marking: Vec::new(),
            extra: E::default(),
        }
    }
}

impl<S: NetSchema, E> NetBuilder<S, E> {
    /// Add an empty place with default attributes and default token slot.
    pub fn add_place(&mut self, name: impl Into<String>) -> PlaceId
    where
        S::PlaceLabel: Default,
        S::Capacity: Default,
        S::PlaceExt: Default,
        S::Token: Default,
    {
        let id = self.net.add_place(name);
        self.marking.push(S::Token::default());
        id
    }

    /// Add a place with explicit attributes and an initial token slot.
    pub fn add_place_with(
        &mut self,
        name: impl Into<String>,
        label: S::PlaceLabel,
        capacity: S::Capacity,
        ext: S::PlaceExt,
        tokens: S::Token,
    ) -> PlaceId {
        let id = self.net.add_place_with(name, label, capacity, ext);
        self.marking.push(tokens);
        id
    }

    /// Add a place with default attributes and an explicit initial token slot.
    pub fn add_place_with_tokens(
        &mut self,
        name: impl Into<String>,
        tokens: S::Token,
    ) -> PlaceId
    where
        S::PlaceLabel: Default,
        S::Capacity: Default,
        S::PlaceExt: Default,
    {
        let id = self.net.add_place(name);
        self.marking.push(tokens);
        id
    }

    /// Add a place initialized with default attributes and mutate it in place.
    pub fn add_place_configured(
        &mut self,
        name: impl Into<String>,
        tokens: S::Token,
        configure: impl FnOnce(&mut Place<S>),
    ) -> PlaceId
    where
        S::PlaceLabel: Default,
        S::Capacity: Default,
        S::PlaceExt: Default,
    {
        let id = self.net.add_place_configured(name, configure);
        self.marking.push(tokens);
        id
    }

    /// Add a transition with default attributes.
    pub fn add_transition(&mut self, name: impl Into<String>) -> TransitionId
    where
        S::TransitionLabel: Default,
        S::Priority: Default,
        S::Timing: Default,
        S::Guard: Default,
        S::Update: Default,
        S::TransitionExt: Default,
    {
        self.net.add_transition(name)
    }

    /// Add a transition with explicit attribute values.
    #[allow(clippy::too_many_arguments)]
    pub fn add_transition_with(
        &mut self,
        name: impl Into<String>,
        label: S::TransitionLabel,
        priority: S::Priority,
        timing: S::Timing,
        guard: S::Guard,
        update: S::Update,
        ext: S::TransitionExt,
    ) -> TransitionId {
        self.net
            .add_transition_with(name, label, priority, timing, guard, update, ext)
    }

    /// Add a transition initialized with default attributes and mutate it in place.
    pub fn add_transition_configured(
        &mut self,
        name: impl Into<String>,
        configure: impl FnOnce(&mut Transition<S>),
    ) -> TransitionId
    where
        S::TransitionLabel: Default,
        S::Priority: Default,
        S::Timing: Default,
        S::Guard: Default,
        S::Update: Default,
        S::TransitionExt: Default,
    {
        self.net.add_transition_configured(name, configure)
    }

    /// Add an arc with default attribute values.
    pub fn add_arc(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
        weight: usize,
    ) where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.net.add_arc(place, transition, direction, weight);
    }

    /// Add an arc with explicit attribute values.
    #[allow(clippy::too_many_arguments)]
    pub fn add_arc_with(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
        weight: usize,
        timing: S::ArcTiming,
        inscription: S::ArcInscription,
        ext: S::ArcExt,
    ) {
        self.net
            .add_arc_with(place, transition, direction, weight, timing, inscription, ext);
    }

    /// Add a weighted input arc (`place -> transition`).
    pub fn add_input(&mut self, place: PlaceId, transition: TransitionId, weight: usize)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Input, weight);
    }

    /// Add a weighted output arc (`transition -> place`).
    pub fn add_output(&mut self, transition: TransitionId, place: PlaceId, weight: usize)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Output, weight);
    }

    /// Add a non-consuming read arc (`place -> transition`).
    pub fn add_read(&mut self, place: PlaceId, transition: TransitionId, weight: usize)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Read, weight);
    }

    /// Add an inhibitor arc blocking `transition` when `place` holds at least `weight` tokens.
    pub fn add_inhibitor(&mut self, place: PlaceId, transition: TransitionId, weight: usize)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Inhibitor, weight);
    }

    /// Add a reset arc emptying `place` when `transition` fires.
    pub fn add_reset(&mut self, place: PlaceId, transition: TransitionId)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Reset, 1);
    }

    /// Add a broadcast arc moving all tokens from `from` to `to` when `transition` fires.
    pub fn add_broadcast(&mut self, from: PlaceId, transition: TransitionId, to: PlaceId)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(from, transition, ArcDir::Broadcast { to }, 1);
    }

    /// Replace the initial token slot of `place`.
    pub fn set_initial_slot(&mut self, place: PlaceId, tokens: S::Token) -> bool {
        if let Some(slot) = self.marking.get_mut(place.index()) {
            *slot = tokens;
            true
        } else {
            false
        }
    }

    /// Return a cloned snapshot of the initial marking.
    pub fn initial_slots(&self) -> Marking<S::Token>
    where
        S::Token: Clone,
    {
        Marking::new(self.marking.clone())
    }

    pub fn num_places(&self) -> usize {
        self.net.num_places()
    }

    pub fn num_transitions(&self) -> usize {
        self.net.num_transitions()
    }

    pub fn net(&self) -> &Net<S> {
        &self.net
    }

    pub fn net_mut(&mut self) -> &mut Net<S> {
        &mut self.net
    }

    pub fn extra(&self) -> &E {
        &self.extra
    }

    pub fn extra_mut(&mut self) -> &mut E {
        &mut self.extra
    }

    pub fn place_mut(&mut self, place: PlaceId) -> Option<&mut Place<S>> {
        self.net.place_mut(place)
    }

    pub fn transition_mut(&mut self, transition: TransitionId) -> Option<&mut Transition<S>> {
        self.net.transition_mut(transition)
    }

    /// Consume the builder and return `(net, initial_marking, extra)`.
    pub fn into_parts(self) -> (Net<S>, Marking<S::Token>, E) {
        (self.net, Marking::new(self.marking), self.extra)
    }

    /// Consume the builder and return `(net, initial_state)`.
    pub fn into_net_and_state(self) -> (Net<S>, State<E, S::Token>) {
        let (net, marking, extra) = self.into_parts();
        (net, State::new(marking, extra))
    }

    /// Alias for [`into_net_and_state`](NetBuilder::into_net_and_state).
    pub fn build(self) -> (Net<S>, State<E, S::Token>) {
        self.into_net_and_state()
    }
}

impl<S: NetSchema<Token = usize>, E> NetBuilder<S, E> {
    /// Add a place holding `tokens` discrete tokens with default attributes.
    pub fn add_marked_place(&mut self, name: impl Into<String>, tokens: usize) -> PlaceId
    where
        S::PlaceLabel: Default,
        S::Capacity: Default,
        S::PlaceExt: Default,
    {
        self.add_place_with_tokens(name, tokens)
    }

    /// Add a place holding `tokens` discrete tokens with explicit attributes.
    pub fn add_marked_place_with(
        &mut self,
        name: impl Into<String>,
        label: S::PlaceLabel,
        capacity: S::Capacity,
        ext: S::PlaceExt,
        tokens: usize,
    ) -> PlaceId {
        self.add_place_with(name, label, capacity, ext, tokens)
    }

    /// Overwrite the initial token count of `place`.
    pub fn set_initial_tokens(&mut self, place: PlaceId, tokens: usize) {
        let _ = self.set_initial_slot(place, tokens);
    }

    /// Return a copy of the initial count marking.
    pub fn initial_marking(&self) -> Marking<usize> {
        self.initial_slots()
    }
}
