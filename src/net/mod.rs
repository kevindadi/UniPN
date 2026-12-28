//! The single schema-generic Petri-net model.
//!
//! Every Petri-net formalism is an instantiation of [`Net<S>`] over a
//! zero-sized [`NetSchema`] marker type describing its place, transition, arc,
//! and token dimensions. Unused dimensions default to zero-sized `()`, paying
//! zero memory overhead per node or arc.
//!
//! Core structural invariants:
//! - every [`Place<S>`] has an `id` (`PlaceId`) and `name`, plus schema-typed
//!   `label`, `capacity`, and `ext`;
//! - every [`Transition<S>`] has an `id` (`TransitionId`) and `name`, plus
//!   schema-typed `label`, `priority`, `timing`, `guard`, `update`, and `ext`;
//! - every [`Arc<S>`] has `place`, `transition`, `direction`, and `weight`,
//!   plus schema-typed `timing`, `inscription`, and `ext`;
//! - markings are dense `Vec<S::Token>` containers kept separate from the net.

mod arc_index;
pub mod builder;
pub mod capabilities;
pub mod firing;
pub mod ids;
pub mod incidence;
pub mod labels;
pub mod schema;
pub mod time;
pub mod token;

use std::fmt;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

use arc_index::ArcIndex;

pub use builder::NetBuilder;
pub use capabilities::{
    BoundedCapacity, CapacityPolicy, FnGuard, FnUpdater, GuardPredicate, GuardVerdict,
    PlaceCapacity, StateUpdater, TransitionPriority, TransitionTiming, VariableAccess,
};
pub use firing::{PriorityView, StatefulNet};
pub use ids::{PlaceId, TransitionId};
pub use incidence::{Incidence, IncidenceMatrix};
pub use labels::{Labeled, NodeLabel, canonical};
pub use schema::{GuardedSchema, LabeledSchema, NetSchema, PriorityTimedSchema, PtSchema};
pub use time::{Interval, IntervalError, UpperBound};
pub use token::{PlaceTokens, TokenAlgebra, TokenBag};

/// A place node parameterized by [`NetSchema`] `S`.
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "S::PlaceLabel: Serialize, S::Capacity: Serialize, S::PlaceExt: Serialize",
    deserialize = "S::PlaceLabel: Deserialize<'de>, S::Capacity: Deserialize<'de>, S::PlaceExt: Deserialize<'de>",
))]
pub struct Place<S: NetSchema = PtSchema> {
    pub id: PlaceId,
    pub name: String,
    pub label: S::PlaceLabel,
    pub capacity: S::Capacity,
    pub ext: S::PlaceExt,
}

impl<S: NetSchema> Clone for Place<S>
where
    S::PlaceLabel: Clone,
    S::Capacity: Clone,
    S::PlaceExt: Clone,
{
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            name: self.name.clone(),
            label: self.label.clone(),
            capacity: self.capacity.clone(),
            ext: self.ext.clone(),
        }
    }
}

impl<S: NetSchema> fmt::Debug for Place<S>
where
    S::PlaceLabel: fmt::Debug,
    S::Capacity: fmt::Debug,
    S::PlaceExt: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Place")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("label", &self.label)
            .field("capacity", &self.capacity)
            .field("ext", &self.ext)
            .finish()
    }
}

impl<S: NetSchema> PartialEq for Place<S>
where
    S::PlaceLabel: PartialEq,
    S::Capacity: PartialEq,
    S::PlaceExt: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.label == other.label
            && self.capacity == other.capacity
            && self.ext == other.ext
    }
}

impl<S: NetSchema> Eq for Place<S>
where
    S::PlaceLabel: Eq,
    S::Capacity: Eq,
    S::PlaceExt: Eq,
{
}

impl<S: NetSchema> Hash for Place<S>
where
    S::PlaceLabel: Hash,
    S::Capacity: Hash,
    S::PlaceExt: Hash,
{
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        self.name.hash(state);
        self.label.hash(state);
        self.capacity.hash(state);
        self.ext.hash(state);
    }
}

impl<S: NetSchema> Place<S> {
    /// Construct a place with default schema attributes.
    pub fn new(id: PlaceId, name: impl Into<String>) -> Self
    where
        S::PlaceLabel: Default,
        S::Capacity: Default,
        S::PlaceExt: Default,
    {
        Self {
            id,
            name: name.into(),
            label: S::PlaceLabel::default(),
            capacity: S::Capacity::default(),
            ext: S::PlaceExt::default(),
        }
    }

    /// Construct a place from explicit field values.
    pub fn from_parts(
        id: PlaceId,
        name: impl Into<String>,
        label: S::PlaceLabel,
        capacity: S::Capacity,
        ext: S::PlaceExt,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            label,
            capacity,
            ext,
        }
    }

    /// Replace the place's label.
    pub fn with_label(mut self, label: S::PlaceLabel) -> Self {
        self.label = label;
        self
    }

    /// Replace the place's capacity specification.
    pub fn with_capacity(mut self, capacity: S::Capacity) -> Self {
        self.capacity = capacity;
        self
    }

    /// Replace the place's extension payload.
    pub fn with_ext(mut self, ext: S::PlaceExt) -> Self {
        self.ext = ext;
        self
    }
}

/// A transition node parameterized by [`NetSchema`] `S`.
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "S::TransitionLabel: Serialize, S::Priority: Serialize, S::Timing: Serialize, S::Guard: Serialize, S::Update: Serialize, S::TransitionExt: Serialize",
    deserialize = "S::TransitionLabel: Deserialize<'de>, S::Priority: Deserialize<'de>, S::Timing: Deserialize<'de>, S::Guard: Deserialize<'de>, S::Update: Deserialize<'de>, S::TransitionExt: Deserialize<'de>",
))]
pub struct Transition<S: NetSchema = PtSchema> {
    pub id: TransitionId,
    pub name: String,
    pub label: S::TransitionLabel,
    pub priority: S::Priority,
    pub timing: S::Timing,
    pub guard: S::Guard,
    pub update: S::Update,
    pub ext: S::TransitionExt,
}

impl<S: NetSchema> Clone for Transition<S>
where
    S::TransitionLabel: Clone,
    S::Priority: Clone,
    S::Timing: Clone,
    S::Guard: Clone,
    S::Update: Clone,
    S::TransitionExt: Clone,
{
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            name: self.name.clone(),
            label: self.label.clone(),
            priority: self.priority.clone(),
            timing: self.timing.clone(),
            guard: self.guard.clone(),
            update: self.update.clone(),
            ext: self.ext.clone(),
        }
    }
}

impl<S: NetSchema> fmt::Debug for Transition<S>
where
    S::TransitionLabel: fmt::Debug,
    S::Priority: fmt::Debug,
    S::Timing: fmt::Debug,
    S::Guard: fmt::Debug,
    S::Update: fmt::Debug,
    S::TransitionExt: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transition")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("label", &self.label)
            .field("priority", &self.priority)
            .field("timing", &self.timing)
            .field("guard", &self.guard)
            .field("update", &self.update)
            .field("ext", &self.ext)
            .finish()
    }
}

impl<S: NetSchema> PartialEq for Transition<S>
where
    S::TransitionLabel: PartialEq,
    S::Priority: PartialEq,
    S::Timing: PartialEq,
    S::Guard: PartialEq,
    S::Update: PartialEq,
    S::TransitionExt: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.label == other.label
            && self.priority == other.priority
            && self.timing == other.timing
            && self.guard == other.guard
            && self.update == other.update
            && self.ext == other.ext
    }
}

impl<S: NetSchema> Eq for Transition<S>
where
    S::TransitionLabel: Eq,
    S::Priority: Eq,
    S::Timing: Eq,
    S::Guard: Eq,
    S::Update: Eq,
    S::TransitionExt: Eq,
{
}

impl<S: NetSchema> Hash for Transition<S>
where
    S::TransitionLabel: Hash,
    S::Priority: Hash,
    S::Timing: Hash,
    S::Guard: Hash,
    S::Update: Hash,
    S::TransitionExt: Hash,
{
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        self.name.hash(state);
        self.label.hash(state);
        self.priority.hash(state);
        self.timing.hash(state);
        self.guard.hash(state);
        self.update.hash(state);
        self.ext.hash(state);
    }
}

impl<S: NetSchema> Transition<S> {
    /// Construct a transition with default schema attributes.
    pub fn new(id: TransitionId, name: impl Into<String>) -> Self
    where
        S::TransitionLabel: Default,
        S::Priority: Default,
        S::Timing: Default,
        S::Guard: Default,
        S::Update: Default,
        S::TransitionExt: Default,
    {
        Self {
            id,
            name: name.into(),
            label: S::TransitionLabel::default(),
            priority: S::Priority::default(),
            timing: S::Timing::default(),
            guard: S::Guard::default(),
            update: S::Update::default(),
            ext: S::TransitionExt::default(),
        }
    }

    /// Construct a transition from explicit field values.
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        id: TransitionId,
        name: impl Into<String>,
        label: S::TransitionLabel,
        priority: S::Priority,
        timing: S::Timing,
        guard: S::Guard,
        update: S::Update,
        ext: S::TransitionExt,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            label,
            priority,
            timing,
            guard,
            update,
            ext,
        }
    }

    /// Replace the transition's label.
    pub fn with_label(mut self, label: S::TransitionLabel) -> Self {
        self.label = label;
        self
    }

    /// Replace the transition's static priority.
    pub fn with_priority(mut self, priority: S::Priority) -> Self {
        self.priority = priority;
        self
    }

    /// Replace the transition's timing specification.
    pub fn with_timing(mut self, timing: S::Timing) -> Self {
        self.timing = timing;
        self
    }

    /// Replace the transition's guard predicate.
    pub fn with_guard(mut self, guard: S::Guard) -> Self {
        self.guard = guard;
        self
    }

    /// Replace the transition's state updater.
    pub fn with_update(mut self, update: S::Update) -> Self {
        self.update = update;
        self
    }

    /// Replace the transition's extension payload.
    pub fn with_ext(mut self, ext: S::TransitionExt) -> Self {
        self.ext = ext;
        self
    }
}

/// Arc direction. `Read` does not consume, `Inhibitor` blocks when the place
/// holds enough tokens, `Reset` empties the place on firing, and
/// `Broadcast { to }` atomically moves all tokens (`0..=N`) from `arc.place`
/// into `to` (`0` tokens is a legal no-op).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ArcDir {
    Input,
    Output,
    Read,
    Inhibitor,
    Reset,
    Broadcast { to: PlaceId },
}

/// An arc connecting a place and a transition, parameterized by [`NetSchema`] `S`.
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "S::ArcTiming: Serialize, S::ArcInscription: Serialize, S::ArcExt: Serialize",
    deserialize = "S::ArcTiming: Deserialize<'de>, S::ArcInscription: Deserialize<'de>, S::ArcExt: Deserialize<'de>",
))]
pub struct Arc<S: NetSchema = PtSchema> {
    pub place: PlaceId,
    pub transition: TransitionId,
    pub direction: ArcDir,
    pub weight: usize,
    pub timing: S::ArcTiming,
    pub inscription: S::ArcInscription,
    pub ext: S::ArcExt,
}

impl<S: NetSchema> Clone for Arc<S>
where
    S::ArcTiming: Clone,
    S::ArcInscription: Clone,
    S::ArcExt: Clone,
{
    fn clone(&self) -> Self {
        Self {
            place: self.place,
            transition: self.transition,
            direction: self.direction,
            weight: self.weight,
            timing: self.timing.clone(),
            inscription: self.inscription.clone(),
            ext: self.ext.clone(),
        }
    }
}

impl<S: NetSchema> fmt::Debug for Arc<S>
where
    S::ArcTiming: fmt::Debug,
    S::ArcInscription: fmt::Debug,
    S::ArcExt: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Arc")
            .field("place", &self.place)
            .field("transition", &self.transition)
            .field("direction", &self.direction)
            .field("weight", &self.weight)
            .field("timing", &self.timing)
            .field("inscription", &self.inscription)
            .field("ext", &self.ext)
            .finish()
    }
}

impl<S: NetSchema> PartialEq for Arc<S>
where
    S::ArcTiming: PartialEq,
    S::ArcInscription: PartialEq,
    S::ArcExt: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.place == other.place
            && self.transition == other.transition
            && self.direction == other.direction
            && self.weight == other.weight
            && self.timing == other.timing
            && self.inscription == other.inscription
            && self.ext == other.ext
    }
}

impl<S: NetSchema> Eq for Arc<S>
where
    S::ArcTiming: Eq,
    S::ArcInscription: Eq,
    S::ArcExt: Eq,
{
}

impl<S: NetSchema> Hash for Arc<S>
where
    S::ArcTiming: Hash,
    S::ArcInscription: Hash,
    S::ArcExt: Hash,
{
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.place.hash(state);
        self.transition.hash(state);
        self.direction.hash(state);
        self.weight.hash(state);
        self.timing.hash(state);
        self.inscription.hash(state);
        self.ext.hash(state);
    }
}

impl<S: NetSchema> Arc<S> {
    /// Construct an arc with default schema attributes.
    pub fn new(
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
        weight: usize,
    ) -> Self
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        Self {
            place,
            transition,
            direction,
            weight,
            timing: S::ArcTiming::default(),
            inscription: S::ArcInscription::default(),
            ext: S::ArcExt::default(),
        }
    }

    /// Construct an arc from explicit field values.
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
        weight: usize,
        timing: S::ArcTiming,
        inscription: S::ArcInscription,
        ext: S::ArcExt,
    ) -> Self {
        Self {
            place,
            transition,
            direction,
            weight,
            timing,
            inscription,
            ext,
        }
    }

    /// Replace the arc's timing specification.
    pub fn with_timing(mut self, timing: S::ArcTiming) -> Self {
        self.timing = timing;
        self
    }

    /// Replace the arc's inscription.
    pub fn with_inscription(mut self, inscription: S::ArcInscription) -> Self {
        self.inscription = inscription;
        self
    }

    /// Replace the arc's extension payload.
    pub fn with_ext(mut self, ext: S::ArcExt) -> Self {
        self.ext = ext;
        self
    }
}

/// The schema-generic Petri net: places, transitions, and indexed arcs.
///
/// Pure structure; no marking lives here. `arcs` is kept private so every
/// mutation maintains the internal arc index. The index is skipped during
/// serialization and rebuilt on deserialization.
#[derive(Serialize)]
#[serde(bound(
    serialize = "Place<S>: Serialize, Transition<S>: Serialize, Arc<S>: Serialize",
))]
pub struct Net<S: NetSchema = PtSchema> {
    pub places: Vec<Place<S>>,
    pub transitions: Vec<Transition<S>>,
    arcs: Vec<Arc<S>>,
    #[serde(skip)]
    index: ArcIndex,
}

impl<S: NetSchema> Clone for Net<S>
where
    Place<S>: Clone,
    Transition<S>: Clone,
    Arc<S>: Clone,
{
    fn clone(&self) -> Self {
        Self {
            places: self.places.clone(),
            transitions: self.transitions.clone(),
            arcs: self.arcs.clone(),
            index: self.index.clone(),
        }
    }
}

impl<S: NetSchema> fmt::Debug for Net<S>
where
    Place<S>: fmt::Debug,
    Transition<S>: fmt::Debug,
    Arc<S>: fmt::Debug,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Net")
            .field("places", &self.places)
            .field("transitions", &self.transitions)
            .field("arcs", &self.arcs)
            .finish()
    }
}

impl<S: NetSchema> PartialEq for Net<S>
where
    Place<S>: PartialEq,
    Transition<S>: PartialEq,
    Arc<S>: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.places == other.places
            && self.transitions == other.transitions
            && self.arcs == other.arcs
            && self.index == other.index
    }
}

impl<S: NetSchema> Eq for Net<S>
where
    Place<S>: Eq,
    Transition<S>: Eq,
    Arc<S>: Eq,
{
}

/// Wire shape of [`Net`]: everything except the derived index.
#[derive(Deserialize)]
#[serde(
    rename = "Net",
    bound(deserialize = "Place<S>: Deserialize<'de>, Transition<S>: Deserialize<'de>, Arc<S>: Deserialize<'de>")
)]
struct NetParts<S: NetSchema> {
    places: Vec<Place<S>>,
    transitions: Vec<Transition<S>>,
    arcs: Vec<Arc<S>>,
}

impl<'de, S: NetSchema> Deserialize<'de> for Net<S>
where
    Place<S>: Deserialize<'de>,
    Transition<S>: Deserialize<'de>,
    Arc<S>: Deserialize<'de>,
{
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let parts = NetParts::<S>::deserialize(deserializer)?;
        Ok(Self::from_parts(
            parts.places,
            parts.transitions,
            parts.arcs,
        ))
    }
}

impl<S: NetSchema> Default for Net<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: NetSchema> Net<S> {
    pub fn new() -> Self {
        Self {
            places: Vec::new(),
            transitions: Vec::new(),
            arcs: Vec::new(),
            index: ArcIndex::default(),
        }
    }

    /// Assemble a net from its three lists, indexing all arcs.
    pub fn from_parts(
        places: Vec<Place<S>>,
        transitions: Vec<Transition<S>>,
        arcs: Vec<Arc<S>>,
    ) -> Self {
        let index = ArcIndex::build(&arcs);
        Self {
            places,
            transitions,
            arcs,
            index,
        }
    }

    /// Decompose the net into `(places, transitions, arcs)`.
    #[allow(clippy::type_complexity)]
    pub fn into_parts(self) -> (Vec<Place<S>>, Vec<Transition<S>>, Vec<Arc<S>>) {
        (self.places, self.transitions, self.arcs)
    }

    pub fn num_places(&self) -> usize {
        self.places.len()
    }

    pub fn num_transitions(&self) -> usize {
        self.transitions.len()
    }

    pub fn place_ids(&self) -> impl Iterator<Item = PlaceId> + '_ {
        self.places.iter().map(|p| p.id)
    }

    pub fn transition_ids(&self) -> impl Iterator<Item = TransitionId> + '_ {
        self.transitions.iter().map(|t| t.id)
    }

    pub fn places_enumerated(&self) -> impl Iterator<Item = (PlaceId, &Place<S>)> {
        self.places.iter().enumerate().map(|(i, p)| (PlaceId(i), p))
    }

    pub fn transitions_enumerated(&self) -> impl Iterator<Item = (TransitionId, &Transition<S>)> {
        self.transitions
            .iter()
            .enumerate()
            .map(|(i, t)| (TransitionId(i), t))
    }

    // ── Nodes ──

    pub fn place(&self, id: PlaceId) -> Option<&Place<S>> {
        self.places.get(id.index())
    }

    pub fn place_mut(&mut self, id: PlaceId) -> Option<&mut Place<S>> {
        self.places.get_mut(id.index())
    }

    pub fn transition(&self, id: TransitionId) -> Option<&Transition<S>> {
        self.transitions.get(id.index())
    }

    pub fn transition_mut(&mut self, id: TransitionId) -> Option<&mut Transition<S>> {
        self.transitions.get_mut(id.index())
    }

    pub fn add_place(&mut self, name: impl Into<String>) -> PlaceId
    where
        S::PlaceLabel: Default,
        S::Capacity: Default,
        S::PlaceExt: Default,
    {
        let id = PlaceId(self.places.len());
        self.places.push(Place::new(id, name));
        id
    }

    pub fn add_place_with(
        &mut self,
        name: impl Into<String>,
        label: S::PlaceLabel,
        capacity: S::Capacity,
        ext: S::PlaceExt,
    ) -> PlaceId {
        let id = PlaceId(self.places.len());
        self.places
            .push(Place::from_parts(id, name, label, capacity, ext));
        id
    }

    pub fn add_place_configured(
        &mut self,
        name: impl Into<String>,
        configure: impl FnOnce(&mut Place<S>),
    ) -> PlaceId
    where
        S::PlaceLabel: Default,
        S::Capacity: Default,
        S::PlaceExt: Default,
    {
        let id = PlaceId(self.places.len());
        let mut place = Place::new(id, name);
        configure(&mut place);
        self.places.push(place);
        id
    }

    pub fn add_transition(&mut self, name: impl Into<String>) -> TransitionId
    where
        S::TransitionLabel: Default,
        S::Priority: Default,
        S::Timing: Default,
        S::Guard: Default,
        S::Update: Default,
        S::TransitionExt: Default,
    {
        let id = TransitionId(self.transitions.len());
        self.transitions.push(Transition::new(id, name));
        id
    }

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
        let id = TransitionId(self.transitions.len());
        self.transitions.push(Transition::from_parts(
            id, name, label, priority, timing, guard, update, ext,
        ));
        id
    }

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
        let id = TransitionId(self.transitions.len());
        let mut transition = Transition::new(id, name);
        configure(&mut transition);
        self.transitions.push(transition);
        id
    }

    // ── Arcs ──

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
        self.arcs.push(Arc::new(place, transition, direction, weight));
        self.index.insert(&self.arcs, self.arcs.len() - 1);
    }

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
        self.arcs.push(Arc::from_parts(
            place,
            transition,
            direction,
            weight,
            timing,
            inscription,
            ext,
        ));
        self.index.insert(&self.arcs, self.arcs.len() - 1);
    }

    pub fn add_input_arc(&mut self, place: PlaceId, transition: TransitionId)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Input, 1);
    }

    pub fn add_output_arc(&mut self, transition: TransitionId, place: PlaceId)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Output, 1);
    }

    pub fn add_read_arc(&mut self, place: PlaceId, transition: TransitionId, weight: usize)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Read, weight);
    }

    pub fn add_inhibitor_arc(&mut self, place: PlaceId, transition: TransitionId, weight: usize)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Inhibitor, weight);
    }

    pub fn add_reset_arc(&mut self, place: PlaceId, transition: TransitionId)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(place, transition, ArcDir::Reset, 1);
    }

    pub fn add_broadcast_arc(&mut self, from: PlaceId, transition: TransitionId, to: PlaceId)
    where
        S::ArcTiming: Default,
        S::ArcInscription: Default,
        S::ArcExt: Default,
    {
        self.add_arc(from, transition, ArcDir::Broadcast { to }, 1);
    }

    /// Every arc, in insertion order.
    pub fn arcs(&self) -> &[Arc<S>] {
        &self.arcs
    }

    /// Overwrite the weight of the arc at `index`; `false` if out of bounds.
    pub fn set_arc_weight(&mut self, index: usize, weight: usize) -> bool {
        let Some(arc) = self.arcs.get_mut(index) else {
            return false;
        };
        arc.weight = weight;
        let transition = arc.transition;
        self.index.refresh_demand(&self.arcs, transition);
        true
    }

    /// The position of the first `place`-`transition` arc in `direction`.
    pub fn find_arc(
        &self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
    ) -> Option<usize> {
        self.index
            .of_transition(transition)
            .iter()
            .copied()
            .find(|&i| self.arcs[i].place == place && self.arcs[i].direction == direction)
    }

    /// All arcs incident to `transition`, in insertion order.
    pub fn arcs_for(&self, transition: TransitionId) -> impl Iterator<Item = &Arc<S>> {
        self.index
            .of_transition(transition)
            .iter()
            .map(|&i| &self.arcs[i])
    }

    /// All arcs incident to `place`, in insertion order.
    pub fn arcs_at(&self, place: PlaceId) -> impl Iterator<Item = &Arc<S>> {
        self.index.of_place(place).iter().map(|&i| &self.arcs[i])
    }

    /// Arcs of a given direction incident to `transition`.
    pub fn arcs_of(
        &self,
        transition: TransitionId,
        direction: ArcDir,
    ) -> impl Iterator<Item = &Arc<S>> {
        self.arcs_for(transition)
            .filter(move |a| a.direction == direction)
    }

    /// The preset of `transition` (`Input` + `Read` + `Inhibitor` arcs).
    pub fn pre_arcs(&self, transition: TransitionId) -> Vec<&Arc<S>> {
        self.arcs_for(transition)
            .filter(|a| {
                matches!(
                    a.direction,
                    ArcDir::Input | ArcDir::Read | ArcDir::Inhibitor
                )
            })
            .collect()
    }

    /// The postset of `transition` (`Output` arcs).
    pub fn post_arcs(&self, transition: TransitionId) -> Vec<&Arc<S>> {
        self.arcs_of(transition, ArcDir::Output).collect()
    }

    /// Whether no arc can remove tokens from `place` (no `Input`, `Reset`, or
    /// `Broadcast` source arc). Read and inhibitor arcs do not consume.
    pub fn is_sink(&self, place: PlaceId) -> bool {
        !self.arcs_at(place).any(|arc| {
            matches!(
                arc.direction,
                ArcDir::Input | ArcDir::Reset | ArcDir::Broadcast { .. }
            )
        })
    }

    /// `transition`'s input weights with parallel arcs summed, from the index.
    pub(crate) fn input_demand(&self, transition: TransitionId) -> &[(PlaceId, usize)] {
        self.index.demand(transition)
    }

    /// Aggregated adjacency snapshot (preset/postset plus read/inhibitor/reset/broadcast).
    pub fn incidence(&self) -> Incidence {
        Incidence::of(self)
    }

    /// Ordinary token-flow matrix `C[p, t] = w_post - w_pre`.
    pub fn incidence_matrix(&self) -> IncidenceMatrix {
        self.incidence().matrix()
    }
}

/// Read-only discrete token-count projection over any marking or state container.
pub trait CountMarkingView {
    /// Number of places represented by this marking view.
    fn num_places(&self) -> usize;

    /// Discrete token count at `place`, or `None` if symbolic/unknown.
    fn tokens_opt(&self, place: PlaceId) -> Option<usize>;

    /// Whether `place` currently holds zero tokens (symbolic slots return `false`).
    fn is_empty_at(&self, place: PlaceId) -> bool {
        self.tokens_opt(place) == Some(0)
    }

    /// Discrete token count at `place`, defaulting to `0` when absent or symbolic.
    fn tokens_or_zero(&self, place: PlaceId) -> usize {
        self.tokens_opt(place).unwrap_or(0)
    }

    /// All place IDs that are currently non-empty.
    fn populated_places(&self) -> Vec<PlaceId> {
        (0..self.num_places())
            .map(PlaceId)
            .filter(|&p| !self.is_empty_at(p))
            .collect()
    }

    /// All populated place IDs not contained in `allowed`.
    fn populated_places_outside(&self, allowed: &std::collections::BTreeSet<PlaceId>) -> Vec<PlaceId> {
        self.populated_places()
            .into_iter()
            .filter(|p| !allowed.contains(p))
            .collect()
    }

    /// Whether any place outside `allowed` currently holds tokens.
    fn has_tokens_outside(&self, allowed: &std::collections::BTreeSet<PlaceId>) -> bool {
        (0..self.num_places())
            .map(PlaceId)
            .any(|p| !allowed.contains(&p) && !self.is_empty_at(p))
    }
}

/// Mutable discrete token-count view for custom marking representations.
pub trait CountMarkingMut: CountMarkingView {
    /// Set the token count of `place`; returns `false` if out of bounds.
    fn set_tokens(&mut self, place: PlaceId, count: usize) -> bool;
}

/// Generic per-place token storage trait decoupled from `Marking<T>(Vec<T>)`.
pub trait TokenStore<T: PlaceTokens> {
    /// Number of place slots in this store.
    fn len(&self) -> usize;

    /// Whether this store has zero place slots.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Borrow the token container at `place`.
    fn get_slot(&self, place: PlaceId) -> Option<&T>;

    /// Replace the token container at `place`; returns `false` if out of bounds.
    fn set_token_slot(&mut self, place: PlaceId, value: T) -> bool;
}

impl<T: PlaceTokens> CountMarkingView for Marking<T> {
    fn num_places(&self) -> usize {
        self.0.len()
    }

    fn tokens_opt(&self, place: PlaceId) -> Option<usize> {
        self.get(place).map_or(Some(0), PlaceTokens::token_count)
    }

    fn is_empty_at(&self, place: PlaceId) -> bool {
        self.get(place).is_none_or(PlaceTokens::is_empty_place)
    }
}

impl CountMarkingMut for Marking<usize> {
    fn set_tokens(&mut self, place: PlaceId, count: usize) -> bool {
        self.set_slot(place, count)
    }
}

impl<T: PlaceTokens> TokenStore<T> for Marking<T> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn get_slot(&self, place: PlaceId) -> Option<&T> {
        self.get(place)
    }

    fn set_token_slot(&mut self, place: PlaceId, value: T) -> bool {
        self.set_slot(place, value)
    }
}

/// A dense marking indexed by [`PlaceId`], generic over the per-place token
/// representation `T` (defaults to ordinary `usize` token counts).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub struct Marking<T = usize>(pub Vec<T>);

impl<T> Marking<T> {
    pub fn new(slots: Vec<T>) -> Self {
        Self(slots)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn get(&self, place: PlaceId) -> Option<&T> {
        self.0.get(place.index())
    }

    pub fn get_mut(&mut self, place: PlaceId) -> Option<&mut T> {
        self.0.get_mut(place.index())
    }

    pub fn set_slot(&mut self, place: PlaceId, value: T) -> bool {
        let Some(slot) = self.0.get_mut(place.index()) else {
            return false;
        };
        *slot = value;
        true
    }

    pub fn iter_slots(&self) -> impl Iterator<Item = (PlaceId, &T)> + '_ {
        self.0.iter().enumerate().map(|(i, slot)| (PlaceId(i), slot))
    }
}

impl<T: PlaceTokens> Marking<T> {
    /// Iterate over all places whose token container is non-empty.
    pub fn iter_populated(&self) -> impl Iterator<Item = (PlaceId, &T)> + '_ {
        self.iter_slots()
            .filter(|(_, slot)| !slot.is_empty_place())
    }

    /// Project every place to its discrete token count (`None` if any place is symbolic).
    pub fn to_count_marking(&self) -> Option<Marking<usize>> {
        let counts = self
            .0
            .iter()
            .map(PlaceTokens::token_count)
            .collect::<Option<Vec<usize>>>()?;
        Some(Marking::new(counts))
    }
}

impl Marking<usize> {
    pub fn tokens(&self, place: PlaceId) -> usize {
        self.0.get(place.index()).copied().unwrap_or(0)
    }

    pub fn set(&mut self, place: PlaceId, count: usize) -> bool {
        self.set_slot(place, count)
    }

    pub fn iter(&self) -> impl Iterator<Item = (PlaceId, usize)> + '_ {
        self.0.iter().enumerate().map(|(i, &c)| (PlaceId(i), c))
    }

    pub fn iter_nonzero(&self) -> impl Iterator<Item = (PlaceId, usize)> + '_ {
        self.iter().filter(|(_, c)| *c > 0)
    }
}

/// A runtime state: generic marking plus an arbitrary per-net `extra` payload.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct State<E = (), T = usize> {
    pub marking: Marking<T>,
    pub extra: E,
}

impl<E, T> State<E, T> {
    pub fn new(marking: Marking<T>, extra: E) -> Self {
        Self { marking, extra }
    }
}

impl<T> AsRef<Marking<T>> for Marking<T> {
    fn as_ref(&self) -> &Marking<T> {
        self
    }
}

impl<E, T> AsRef<Marking<T>> for State<E, T> {
    fn as_ref(&self) -> &Marking<T> {
        &self.marking
    }
}

impl<T> std::ops::Index<usize> for Marking<T> {
    type Output = T;

    fn index(&self, index: usize) -> &T {
        &self.0[index]
    }
}

impl<T> std::ops::Index<PlaceId> for Marking<T> {
    type Output = T;

    fn index(&self, place: PlaceId) -> &T {
        &self.0[place.index()]
    }
}

/// Add `weight` to `key`'s entry in an association list, inserting it if absent.
///
/// Saturates rather than overflowing.
pub(crate) fn accumulate<K: PartialEq>(list: &mut Vec<(K, usize)>, key: K, weight: usize) {
    if let Some((_, total)) = list.iter_mut().find(|(k, _)| *k == key) {
        *total = total.saturating_add(weight);
    } else {
        list.push((key, weight));
    }
}
