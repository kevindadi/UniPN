//! Discrete LPN superclass payloads, [`UniversalNet`], [`UniversalModel`], and [`UniversalBuilder`].
//!
//! This module defines the single structural representation shared across the
//! UniPN superclass hierarchy. Ordinary P/T nets, labeled nets, and
//! concurrency-role nets all live inside [`UniversalModel`] without loss of
//! structure or semantics, while keeping extension metadata fields ready for
//! timed/stochastic (GTSPN) and color/data (CPN/HLPN) profiles.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::net::{
    ArcDir, ControlSub, Marking, Net, NetBuilder, PlaceClass, PlaceId, TokenBag, TransitionId,
    TransitionRole,
};

use super::expr::{BoolExpr, DataVal, Expr, VarUpdate};
use super::gtspn::{ArcTiming, Distribution, DistributionError, TimingSpec};
use super::hlpn::{ArcDataSpec, ColorSort, DataStoreSpec, TransitionDataSpec};
use super::interval::Interval;
use super::param::{ParamSpec, TokenInit};
use super::profile::{DegradationReport, ProfileFlag, UnipnProfile};

/// How a bounded place responds when a transition tries to push its token
/// count above `capacity` (or overflow `usize`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CapacityPolicy {
    /// Reject the firing if the destination would exceed its capacity or
    /// overflow `usize` (matches `CvnNet` and `LabeledNet`).
    #[default]
    Reject,
    /// Clamp the resulting token count to `capacity` and let the firing
    /// succeed (matches `PtNet` and saturating `TimedNet` places).
    Clamp,
}

/// Structural concurrency role carried by a [`UniversalPlace`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PlaceRoleTag {
    /// Unclassified place without a control/resource distinction.
    #[default]
    Generic,
    /// A point in a thread's control flow.
    Control(ControlSub),
    /// A shared resource such as a mutex, semaphore, or channel.
    Resource,
}

impl From<PlaceClass<()>> for PlaceRoleTag {
    fn from(class: PlaceClass<()>) -> Self {
        match class {
            PlaceClass::Control(sub) => Self::Control(sub),
            PlaceClass::Resource(()) => Self::Resource,
        }
    }
}

impl<R> From<&PlaceClass<R>> for PlaceRoleTag {
    fn from(class: &PlaceClass<R>) -> Self {
        match class {
            PlaceClass::Control(sub) => Self::Control(*sub),
            PlaceClass::Resource(_) => Self::Resource,
        }
    }
}

/// Concurrency role predicates preserved across lifts from frontends that
/// implement [`TransitionRole`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TransitionRoleFlags {
    pub acquire: bool,
    pub release: bool,
    pub thread_spawn: bool,
    pub thread_join: bool,
    pub atomic: bool,
    pub unsafe_access: bool,
    pub blocking_wait: bool,
}

impl TransitionRoleFlags {
    /// Capture all seven [`TransitionRole`] predicates from `role`.
    pub fn from_role<T: TransitionRole>(role: &T) -> Self {
        Self {
            acquire: role.is_acquire(),
            release: role.is_release(),
            thread_spawn: role.is_thread_spawn(),
            thread_join: role.is_thread_join(),
            atomic: role.is_atomic(),
            unsafe_access: role.is_unsafe_access(),
            blocking_wait: role.is_blocking_wait(),
        }
    }

    /// Whether no concurrency role predicates are set.
    pub const fn is_empty(&self) -> bool {
        !(self.acquire
            || self.release
            || self.thread_spawn
            || self.thread_join
            || self.atomic
            || self.unsafe_access
            || self.blocking_wait)
    }
}

/// Place kind payload for [`UniversalNet`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UniversalPlace {
    /// Canonical place label (empty string for unlabeled places).
    pub label: String,
    /// Optional source location anchor.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub span: String,
    /// Structural control/resource role.
    #[serde(default)]
    pub role: PlaceRoleTag,
    /// Optional token capacity; `None` means unbounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<usize>,
    /// Policy applied when output or broadcast tokens would exceed `capacity`.
    #[serde(default)]
    pub capacity_policy: CapacityPolicy,
    /// Whether overflow clamping on this place is intentional saturation.
    #[serde(default)]
    pub saturate: bool,
    /// Optional token color sort (CPN / HLPN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_sort: Option<ColorSort>,
    /// Extensible key-value metadata for lossless round-trips and codecs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl UniversalPlace {
    /// Create an unlabeled, unbounded place with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an unbounded place with `label`.
    pub fn labeled(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// Set the place's structural [`PlaceRoleTag`].
    pub fn with_role(mut self, role: PlaceRoleTag) -> Self {
        self.role = role;
        self
    }

    /// Set the place's token capacity and overflow policy.
    pub fn with_capacity(mut self, capacity: Option<usize>, policy: CapacityPolicy) -> Self {
        self.capacity = capacity;
        self.capacity_policy = policy;
        self
    }

    /// Set the source span annotation.
    pub fn with_span(mut self, span: impl Into<String>) -> Self {
        self.span = span.into();
        self
    }

    /// Mark whether clamping overflow on this place is intentional saturation.
    pub fn with_saturate(mut self, saturate: bool) -> Self {
        self.saturate = saturate;
        self
    }

    /// Set the token [`ColorSort`] carried by this place.
    pub fn with_color_sort(mut self, sort: ColorSort) -> Self {
        self.color_sort = Some(sort);
        self
    }
}

/// Transition kind payload for [`UniversalNet`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UniversalTransition {
    /// Canonical transition label (empty string denotes silent / tau).
    pub label: String,
    /// Captured concurrency role predicates.
    #[serde(default)]
    pub role: TransitionRoleFlags,
    /// Static preemption priority (higher fires first under [`PriorityView`](super::PriorityView)).
    #[serde(default)]
    pub priority: i32,
    /// Optional timing and stochastic firing annotation (GTSPN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<TimingSpec>,
    /// Optional data guard, update, and variable read/write metadata (HLPN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<TransitionDataSpec>,
    /// Extensible key-value metadata for lossless round-trips and codecs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl UniversalTransition {
    /// Create an unlabeled transition with priority `0`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a transition with `label` and priority `0`.
    pub fn labeled(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// Set the transition's concurrency role flags.
    pub fn with_role(mut self, role: TransitionRoleFlags) -> Self {
        self.role = role;
        self
    }

    /// Set the transition's static preemption priority.
    pub fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Set the transition's GTSPN [`TimingSpec`], synchronizing `priority`
    /// from [`Distribution::Immediate`] when `self.priority` is still `0`.
    pub fn with_timing(mut self, timing: TimingSpec) -> Self {
        if self.priority == 0
            && let Some(Distribution::Immediate { priority, .. }) = timing.distribution
        {
            self.priority = priority;
        }
        self.timing = Some(timing);
        self
    }

    /// Set the transition's HLPN [`TransitionDataSpec`].
    pub fn with_data(mut self, data: TransitionDataSpec) -> Self {
        self.data = Some(data);
        self
    }

    /// Return `None` for silent (empty-label) transitions and `Some(label)` otherwise.
    pub fn observable_label(&self) -> Option<&str> {
        if self.label.is_empty() {
            None
        } else {
            Some(&self.label)
        }
    }
}

/// Arc kind payload for [`UniversalNet`], carrying optional token age timing
/// (GTSPN), color/data inscriptions (CPN/HLPN), and extensible metadata.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UniversalArc {
    /// Optional token age interval annotation (TAPAAL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<ArcTiming>,
    /// Optional guard, update, scope-drop, havoc, or colored arc expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ArcDataSpec>,
    /// Extensible key-value metadata for lossless round-trips and codecs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
}

impl UniversalArc {
    /// Attach an [`ArcTiming`] annotation to this arc.
    pub fn with_timing(mut self, timing: ArcTiming) -> Self {
        self.timing = Some(timing);
        self
    }

    /// Attach an [`ArcDataSpec`] inscription to this arc.
    pub fn with_data(mut self, data: ArcDataSpec) -> Self {
        self.data = Some(data);
        self
    }
}

/// The universal Petri-net graph over [`UniversalPlace`], [`UniversalTransition`],
/// and [`UniversalArc`].
pub type UniversalNet = Net<UniversalPlace, UniversalTransition, UniversalArc>;

/// Self-contained universal model: net structure, unified initial marking
/// ([`TokenInit`]), active [`UnipnProfile`], optional [`DataStoreSpec`],
/// optional [`ParamSpec`], and accumulated [`DegradationReport`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UniversalModel {
    pub net: UniversalNet,
    pub initial: Marking<TokenInit>,
    pub profiles: UnipnProfile,
    #[serde(default, skip_serializing_if = "DataStoreSpec::is_empty")]
    pub data_store: DataStoreSpec,
    #[serde(default, skip_serializing_if = "ParamSpec::is_empty")]
    pub param_spec: ParamSpec,
    #[serde(default)]
    pub degradations: DegradationReport,
}

impl UniversalModel {
    /// Create a model from `net` and `initial`, inferring active flags
    /// and starting with empty [`DataStoreSpec`], [`ParamSpec`], and [`DegradationReport`].
    pub fn new(net: UniversalNet, initial: impl Into<Marking<TokenInit>>) -> Self {
        let initial = initial.into();
        let data_store = DataStoreSpec::default();
        let param_spec = ParamSpec::default();
        let profiles = Self::infer_profile_with_store(&net, &initial, &data_store, &param_spec);
        Self {
            net,
            initial,
            profiles,
            data_store,
            param_spec,
            degradations: DegradationReport::new(),
        }
    }

    /// Create a model with an explicit [`UnipnProfile`] and empty
    /// [`DataStoreSpec`], [`ParamSpec`], and [`DegradationReport`].
    pub fn with_profiles(
        net: UniversalNet,
        initial: impl Into<Marking<TokenInit>>,
        profiles: UnipnProfile,
    ) -> Self {
        Self {
            net,
            initial: initial.into(),
            profiles,
            data_store: DataStoreSpec::default(),
            param_spec: ParamSpec::default(),
            degradations: DegradationReport::new(),
        }
    }

    /// Attach an initial [`DataStoreSpec`] and union any inferred flags
    /// into `self.profiles` without clearing caller-supplied flags.
    pub fn with_data_store(mut self, store: DataStoreSpec) -> Self {
        let inferred =
            Self::infer_profile_with_store(&self.net, &self.initial, &store, &self.param_spec);
        self.profiles |= inferred;
        self.data_store = store;
        self
    }

    /// Attach a [`ParamSpec`] and union any inferred flags into `self.profiles`.
    pub fn with_param_spec(mut self, spec: ParamSpec) -> Self {
        let inferred =
            Self::infer_profile_with_store(&self.net, &self.initial, &self.data_store, &spec);
        self.profiles |= inferred;
        self.param_spec = spec;
        self
    }

    /// Project the initial marking to discrete token counts (`None` if any place is symbolic).
    pub fn initial_count_marking(&self) -> Option<Marking<usize>> {
        self.initial.to_count_marking()
    }

    /// Check whether a structural P-semiflow is a behavioral invariant of this
    /// model, guarding against colored/opaque/dynamic `Input`/`Output` arc terms
    /// whose effective token count may differ from `arc.weight`.
    pub fn p_invariant_status(
        &self,
        semiflow: &crate::analysis::invariants::PSemiflow,
    ) -> crate::analysis::invariants::InvariantStatus {
        use crate::analysis::invariants::InvariantStatus;

        let mut non_uniform = Vec::new();
        for arc in self.net.arcs() {
            if !matches!(arc.direction, ArcDir::Input | ArcDir::Output) {
                continue;
            }
            if semiflow.coefficient(arc.place) == 0 {
                continue;
            }
            let Some(data) = &arc.kind.data else {
                continue;
            };
            let is_non_uniform = if arc.direction == ArcDir::Input {
                if !data.input_patterns.is_empty() {
                    let sum: Option<usize> = data.input_patterns.iter().try_fold(0usize, |acc, t| {
                        match t.multiplicity {
                            Expr::Lit(super::expr::Val::Concrete(super::expr::ConcreteVal::Int(n)))
                                if n > 0 =>
                            {
                                acc.checked_add(usize::try_from(n).ok()?)
                            }
                            _ => None,
                        }
                    });
                    sum != Some(arc.weight)
                } else {
                    data.arc_expr.is_some()
                }
            } else if !data.output_terms.is_empty() {
                let sum: Option<usize> = data.output_terms.iter().try_fold(0usize, |acc, t| {
                    match t.multiplicity {
                        Expr::Lit(super::expr::Val::Concrete(super::expr::ConcreteVal::Int(n)))
                            if n > 0 =>
                        {
                            acc.checked_add(usize::try_from(n).ok()?)
                        }
                        _ => None,
                    }
                });
                sum != Some(arc.weight)
            } else {
                data.arc_expr.is_some()
            };
            if is_non_uniform && !non_uniform.contains(&arc.place) {
                non_uniform.push(arc.place);
            }
        }
        if !non_uniform.is_empty() {
            non_uniform.sort_by_key(|p| p.index());
            return InvariantStatus::NonUniformArcInSupport(non_uniform);
        }
        crate::analysis::invariants::p_invariant_status(&self.net, semiflow, &self.initial)
    }

    /// Infer the feature flags actually used by `net`.
    pub fn infer_profile(net: &UniversalNet) -> UnipnProfile {
        Self::infer_profile_with_store(
            net,
            &Marking::new(Vec::new()),
            &DataStoreSpec::default(),
            &ParamSpec::default(),
        )
    }

    /// Infer the feature flags actually used by `net`, `initial`, `store`, and `param_spec`.
    pub fn infer_profile_with_store(
        net: &UniversalNet,
        initial: &Marking<TokenInit>,
        store: &DataStoreSpec,
        param_spec: &ParamSpec,
    ) -> UnipnProfile {
        let mut profile = UnipnProfile::PT;

        let has_labels_or_roles = net
            .places
            .iter()
            .any(|p| !p.kind.label.is_empty() || p.kind.role != PlaceRoleTag::Generic)
            || net
                .transitions
                .iter()
                .any(|t| !t.kind.label.is_empty() || !t.kind.role.is_empty());
        if has_labels_or_roles {
            profile.insert(ProfileFlag::Labeled);
        }

        let has_extended_arcs = net.arcs().iter().any(|arc| {
            matches!(
                arc.direction,
                ArcDir::Read | ArcDir::Inhibitor | ArcDir::Reset | ArcDir::Broadcast { .. }
            )
        });
        if has_extended_arcs {
            profile.insert(ProfileFlag::ExtendedArcs);
        }

        if net.transitions.iter().any(|t| t.kind.priority != 0) {
            profile.insert(ProfileFlag::Priority);
        }

        if net.transitions.iter().any(|t| t.kind.timing.is_some()) {
            profile.insert(ProfileFlag::Time);
        }

        if net
            .transitions
            .iter()
            .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.distribution.is_some()))
        {
            profile.insert(ProfileFlag::Time);
            profile.insert(ProfileFlag::Stochastic);
        }

        if net
            .arcs()
            .iter()
            .any(|a| a.kind.timing.as_ref().is_some_and(|at| at.age_interval.is_some()))
        {
            profile.insert(ProfileFlag::ArcTime);
        }

        let has_color = net
            .places
            .iter()
            .any(|p| p.kind.color_sort.as_ref().is_some_and(ColorSort::is_colored))
            || net
                .arcs()
                .iter()
                .any(|a| a.kind.data.as_ref().is_some_and(ArcDataSpec::has_color))
            || initial.0.iter().any(TokenInit::has_colored_tokens);
        if has_color {
            profile.insert(ProfileFlag::Color);
        }

        let has_data = net
            .transitions
            .iter()
            .any(|t| t.kind.data.as_ref().is_some_and(|d| !d.is_empty()))
            || net
                .arcs()
                .iter()
                .any(|a| a.kind.data.as_ref().is_some_and(ArcDataSpec::has_data))
            || store.has_data();
        if has_data {
            profile.insert(ProfileFlag::Data);
        }

        let has_params = !param_spec.is_empty()
            || initial.0.iter().any(TokenInit::has_params)
            || net.transitions.iter().any(|t| {
                t.kind
                    .timing
                    .as_ref()
                    .and_then(|ts| ts.param_interval.as_ref())
                    .is_some_and(|pi| pi.has_params())
                    || t.kind
                        .data
                        .as_ref()
                        .is_some_and(|d| d.has_params())
            })
            || net
                .arcs()
                .iter()
                .any(|a| a.kind.data.as_ref().is_some_and(ArcDataSpec::has_params));
        if has_params {
            profile.insert(ProfileFlag::Parametric);
        }

        profile
    }
}

/// Builder alias for constructing a [`UniversalModel`] with unified [`TokenInit`] slots.
pub type UniversalBuilder = NetBuilder<UniversalPlace, UniversalTransition, UniversalArc, (), TokenInit>;

impl UniversalBuilder {
    /// Add a place holding `tokens` ordinary black-dot tokens.
    pub fn add_marked_place(
        &mut self,
        name: impl Into<String>,
        kind: UniversalPlace,
        tokens: usize,
    ) -> PlaceId {
        self.add_place_with_tokens(name, kind, TokenInit::Count(tokens))
    }

    /// Add a place initialized with a concrete typed/numeric [`TokenBag<DataVal>`].
    pub fn add_bag_place(
        &mut self,
        name: impl Into<String>,
        kind: UniversalPlace,
        bag: TokenBag<DataVal>,
    ) -> PlaceId {
        self.add_place_with_tokens(name, kind, TokenInit::Bag(bag))
    }

    /// Add a place initialized with a symbolic token-count expression.
    pub fn add_symbolic_place(
        &mut self,
        name: impl Into<String>,
        kind: UniversalPlace,
        count: Expr,
    ) -> PlaceId {
        self.add_place_with_tokens(name, kind, TokenInit::Symbolic(count))
    }

    /// Overwrite the initial token count of `place`.
    pub fn set_initial_tokens(&mut self, place: PlaceId, tokens: usize) {
        let _ = self.set_initial_slot(place, TokenInit::Count(tokens));
    }

    /// Return a copy of the initial [`TokenInit`] marking.
    pub fn initial_marking(&self) -> Marking<TokenInit> {
        self.initial_slots()
    }
    /// Add a labeled, unbounded place holding `tokens`.
    pub fn add_labeled_place(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        tokens: usize,
    ) -> PlaceId {
        self.add_marked_place(name, UniversalPlace::labeled(label), tokens)
    }

    /// Add a labeled, bounded place holding `tokens` with overflow `policy`.
    pub fn add_bounded_place(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        tokens: usize,
        capacity: usize,
        policy: CapacityPolicy,
    ) -> PlaceId {
        let kind = UniversalPlace::labeled(label).with_capacity(Some(capacity), policy);
        self.add_marked_place(name, kind, tokens)
    }

    /// Add a labeled transition with priority `0`.
    pub fn add_labeled_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
    ) -> TransitionId {
        self.add_transition(name, UniversalTransition::labeled(label))
    }

    /// Add a labeled transition with an explicit static `priority`.
    pub fn add_priority_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        priority: i32,
    ) -> TransitionId {
        self.add_transition(
            name,
            UniversalTransition::labeled(label).with_priority(priority),
        )
    }

    /// Add a labeled transition carrying a GTSPN [`TimingSpec`].
    pub fn add_timed_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        timing: TimingSpec,
    ) -> TransitionId {
        self.add_transition(name, UniversalTransition::labeled(label).with_timing(timing))
    }

    /// Add a labeled transition carrying a validated stochastic [`Distribution`],
    /// copying `priority` when `distribution` is [`Distribution::Immediate`].
    pub fn add_stochastic_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        distribution: Distribution,
    ) -> Result<TransitionId, DistributionError> {
        let priority = match distribution {
            Distribution::Immediate { priority, .. } => priority,
            _ => 0,
        };
        let (timing, _) = TimingSpec::from_distribution(distribution)?;
        Ok(self.add_transition(
            name,
            UniversalTransition::labeled(label)
                .with_priority(priority)
                .with_timing(timing),
        ))
    }

    /// Add a weighted input arc carrying a TAPAAL token `age` interval.
    pub fn add_timed_input(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        weight: usize,
        age: Interval,
    ) {
        self.add_arc(
            place,
            transition,
            ArcDir::Input,
            weight,
            UniversalArc::default().with_timing(ArcTiming::age(age)),
        );
    }

    /// Add a labeled, unbounded place carrying a [`ColorSort`] holding `tokens`.
    pub fn add_colored_place(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        tokens: usize,
        sort: ColorSort,
    ) -> PlaceId {
        self.add_marked_place(
            name,
            UniversalPlace::labeled(label).with_color_sort(sort),
            tokens,
        )
    }

    /// Add a weighted input arc guarded by a three-valued [`BoolExpr`].
    pub fn add_guarded_input(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        weight: usize,
        guard: BoolExpr,
    ) {
        self.add_arc(
            place,
            transition,
            ArcDir::Input,
            weight,
            UniversalArc::default().with_data(ArcDataSpec::guard(guard)),
        );
    }

    /// Add a weighted output arc applying a simultaneous [`VarUpdate`].
    pub fn add_update_output(
        &mut self,
        transition: TransitionId,
        place: PlaceId,
        weight: usize,
        update: VarUpdate,
    ) {
        self.add_arc(
            place,
            transition,
            ArcDir::Output,
            weight,
            UniversalArc::default().with_data(ArcDataSpec::update(update)),
        );
    }

    /// Add a directed arc carrying a colored arc expression.
    pub fn add_colored_arc(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
        weight: usize,
        arc_expr: impl Into<String>,
    ) {
        self.add_arc(
            place,
            transition,
            direction,
            weight,
            UniversalArc::default().with_data(ArcDataSpec::arc_expr(arc_expr)),
        );
    }

    /// Add a weighted input arc from `place` to `transition`.
    pub fn add_input(&mut self, place: PlaceId, transition: TransitionId, weight: usize) {
        self.add_arc(
            place,
            transition,
            ArcDir::Input,
            weight,
            UniversalArc::default(),
        );
    }

    /// Add a weighted output arc from `transition` to `place`.
    pub fn add_output(&mut self, transition: TransitionId, place: PlaceId, weight: usize) {
        self.add_arc(
            place,
            transition,
            ArcDir::Output,
            weight,
            UniversalArc::default(),
        );
    }

    /// Add a read (non-consuming) arc from `place` to `transition`.
    pub fn add_read(&mut self, place: PlaceId, transition: TransitionId, weight: usize) {
        self.add_arc(
            place,
            transition,
            ArcDir::Read,
            weight,
            UniversalArc::default(),
        );
    }

    /// Add an inhibitor arc blocking `transition` when `place` holds at least `weight` tokens.
    pub fn add_inhibitor(&mut self, place: PlaceId, transition: TransitionId, weight: usize) {
        self.add_arc(
            place,
            transition,
            ArcDir::Inhibitor,
            weight,
            UniversalArc::default(),
        );
    }

    /// Add a reset arc emptying `place` when `transition` fires.
    pub fn add_reset(&mut self, place: PlaceId, transition: TransitionId) {
        self.add_arc(
            place,
            transition,
            ArcDir::Reset,
            1,
            UniversalArc::default(),
        );
    }

    /// Add a broadcast arc moving all tokens from `from` to `to` when `transition` fires.
    pub fn add_broadcast(&mut self, from: PlaceId, transition: TransitionId, to: PlaceId) {
        self.add_arc(
            from,
            transition,
            ArcDir::Broadcast { to },
            1,
            UniversalArc::default(),
        );
    }

    /// Finish construction and return a [`UniversalModel`] with inferred profiles.
    pub fn build_model(self) -> UniversalModel {
        let (net, initial, ()) = self.into_parts();
        UniversalModel::new(net, initial)
    }
}
