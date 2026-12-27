//! Generic construction: a net plus the initial state being accumulated.
//!
//! [`Net`] deliberately holds no marking, so everything that builds a net has
//! to carry the initial token counts alongside it and keep the two index spaces
//! aligned. That bookkeeping is identical for every frontend and lives here.
//!
//! A frontend does not wrap this type — it *is* this type, instantiated:
//! [`UniversalBuilder`](crate::universal::UniversalBuilder) is an alias that
//! adds profile-specific helpers in its own `impl` block. The `E` parameter
//! mirrors [`State`]'s `extra`: whatever a caller accumulates besides the
//! marking.

use crate::net::{ArcDir, Marking, Net, PlaceId, State, TransitionId};

/// A net and its initial marking under construction, plus a frontend-specific
/// `extra` payload (`()` when the marking is the whole initial state) and
/// generic per-place token slot `T` (defaults to `usize`).
#[derive(Clone, Debug, PartialEq)]
pub struct NetBuilder<PK = (), TK = (), AK = (), E = (), T = usize> {
    net: Net<PK, TK, AK>,
    marking: Vec<T>,
    extra: E,
}

impl<PK, TK, AK, E: Default, T> Default for NetBuilder<PK, TK, AK, E, T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<PK, TK, AK, E: Default, T> NetBuilder<PK, TK, AK, E, T> {
    pub fn new() -> Self {
        Self {
            net: Net::new(),
            marking: Vec::new(),
            extra: E::default(),
        }
    }
}

impl<PK, TK, AK, E, T: Default> NetBuilder<PK, TK, AK, E, T> {
    /// Add an empty place. Keeps the marking aligned with the place ids, which
    /// is the one invariant this type exists to maintain.
    pub fn add_place(&mut self, name: impl Into<String>, kind: PK) -> PlaceId {
        let id = self.net.add_place(name, kind);
        self.marking.push(T::default());
        id
    }
}

impl<PK, TK, AK, E, T> NetBuilder<PK, TK, AK, E, T> {
    /// Add a place initialized with an explicit token slot `tokens`.
    pub fn add_place_with_tokens(
        &mut self,
        name: impl Into<String>,
        kind: PK,
        tokens: T,
    ) -> PlaceId {
        let id = self.net.add_place(name, kind);
        self.marking.push(tokens);
        id
    }

    pub fn add_transition(&mut self, name: impl Into<String>, kind: TK) -> TransitionId {
        self.net.add_transition(name, kind)
    }

    pub fn add_arc(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
        weight: usize,
        kind: AK,
    ) {
        self.net.add_arc(place, transition, direction, weight, kind);
    }

    pub fn set_initial_slot(&mut self, place: PlaceId, tokens: T) -> bool {
        if let Some(slot) = self.marking.get_mut(place.index()) {
            *slot = tokens;
            true
        } else {
            false
        }
    }

    pub fn initial_slots(&self) -> Marking<T>
    where
        T: Clone,
    {
        Marking::new(self.marking.clone())
    }

    pub fn num_places(&self) -> usize {
        self.net.num_places()
    }

    pub fn num_transitions(&self) -> usize {
        self.net.num_transitions()
    }

    /// The net being built (read-only view).
    pub fn net(&self) -> &Net<PK, TK, AK> {
        &self.net
    }

    /// The net being built, mutably — for the arc-rewriting a frontend builder
    /// needs (P/T weight accumulation).
    pub fn net_mut(&mut self) -> &mut Net<PK, TK, AK> {
        &mut self.net
    }

    pub fn extra(&self) -> &E {
        &self.extra
    }

    pub fn extra_mut(&mut self) -> &mut E {
        &mut self.extra
    }

    /// Mutable access to a place's kind (post-creation mutation).
    pub fn place_kind_mut(&mut self, place: PlaceId) -> Option<&mut PK> {
        self.net.places.get_mut(place.index()).map(|p| &mut p.kind)
    }

    /// Mutable access to a transition's kind (post-creation mutation).
    pub fn transition_kind_mut(&mut self, transition: TransitionId) -> Option<&mut TK> {
        self.net
            .transitions
            .get_mut(transition.index())
            .map(|t| &mut t.kind)
    }

    /// The finished net, its initial marking, and the accumulated extra.
    pub fn into_parts(self) -> (Net<PK, TK, AK>, Marking<T>, E) {
        (self.net, Marking::new(self.marking), self.extra)
    }

    /// The finished net and its initial [`State`].
    pub fn into_net_and_state(self) -> (Net<PK, TK, AK>, State<E, T>) {
        let (net, marking, extra) = self.into_parts();
        (net, State::new(marking, extra))
    }

    /// Alias for [`into_net_and_state`](NetBuilder::into_net_and_state).
    pub fn build(self) -> (Net<PK, TK, AK>, State<E, T>) {
        self.into_net_and_state()
    }
}

impl<PK, TK, AK, E> NetBuilder<PK, TK, AK, E, usize> {
    /// Add a place already holding `tokens` discrete tokens.
    pub fn add_marked_place(
        &mut self,
        name: impl Into<String>,
        kind: PK,
        tokens: usize,
    ) -> PlaceId {
        self.add_place_with_tokens(name, kind, tokens)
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
