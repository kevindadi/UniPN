//! Universal Petri-net schema ([`UniversalSchema`]), [`UniversalNet`],
//! [`UniversalModel`], and [`UniversalBuilder`].
//!
//! `UniversalSchema` is one built-in instantiation of [`NetSchema`] providing
//! the full interchangeable IR used by UniPN's external codecs, JSON envelope,
//! degradation ledger, and higher-order / joint timed execution engines.

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::net::{
    Arc, ArcDir, BoundedCapacity, CapacityPolicy, Marking, Net, NetBuilder, NetSchema, Place,
    PlaceId, PlaceTokens, TokenBag, Transition, TransitionId,
};

pub use crate::net::NodeLabel;

use super::expr::{BoolExpr, ConcreteVal, DataVal, Expr, Val, VarUpdate};
use super::gtspn::{ArcTiming, Distribution, DistributionError, TimingSpec};
use super::hlpn::{ArcDataSpec, ColorSort, DataStoreSpec, TransitionDataSpec};
use super::interval::Interval;
use super::param::{ParamSpec, TokenInit};
use super::profile::{DegradationReport, ProfileFlag, UnipnProfile};

/// Place extension payload carried by [`UniversalSchema`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UniversalPlaceExt<PE = ()> {
    /// Optional token color sort (CPN / HLPN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_sort: Option<ColorSort>,
    /// Extensible key-value metadata for lossless round-trips and codecs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Caller-defined strongly-typed extension payload (`()` by default).
    pub custom: PE,
}

impl<PE: Default> Default for UniversalPlaceExt<PE> {
    fn default() -> Self {
        Self::with_custom(PE::default())
    }
}

impl<PE> UniversalPlaceExt<PE> {
    /// Construct a place extension carrying `custom`.
    pub fn with_custom(custom: PE) -> Self {
        Self {
            color_sort: None,
            metadata: BTreeMap::new(),
            custom,
        }
    }

    /// Set the token [`ColorSort`].
    pub fn with_color_sort(mut self, sort: ColorSort) -> Self {
        self.color_sort = Some(sort);
        self
    }

    /// Transform the custom payload `PE -> PE2`, preserving metadata and color sort.
    pub fn map_custom<PE2>(self, f: impl FnOnce(PE) -> PE2) -> UniversalPlaceExt<PE2> {
        UniversalPlaceExt {
            color_sort: self.color_sort,
            metadata: self.metadata,
            custom: f(self.custom),
        }
    }
}

/// Transition extension payload carried by [`UniversalSchema`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UniversalTransitionExt<TE = ()> {
    /// Optional external guard expression text (CPN / Data PN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard_expr: Option<String>,
    /// Names of shared variables read by this transition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads_vars: Vec<String>,
    /// Names of shared variables written by this transition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes_vars: Vec<String>,
    /// Extensible key-value metadata for lossless round-trips and codecs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Caller-defined strongly-typed extension payload (`()` by default).
    pub custom: TE,
}

impl<TE: Default> Default for UniversalTransitionExt<TE> {
    fn default() -> Self {
        Self::with_custom(TE::default())
    }
}

impl<TE> UniversalTransitionExt<TE> {
    /// Construct a transition extension carrying `custom`.
    pub fn with_custom(custom: TE) -> Self {
        Self {
            guard_expr: None,
            reads_vars: Vec::new(),
            writes_vars: Vec::new(),
            metadata: BTreeMap::new(),
            custom,
        }
    }

    /// Whether any data-related metadata (`guard_expr`, `reads_vars`, `writes_vars`) is populated.
    pub fn has_data(&self) -> bool {
        self.guard_expr.is_some() || !self.reads_vars.is_empty() || !self.writes_vars.is_empty()
    }

    /// Transform the custom payload `TE -> TE2`, preserving data metadata.
    pub fn map_custom<TE2>(self, f: impl FnOnce(TE) -> TE2) -> UniversalTransitionExt<TE2> {
        UniversalTransitionExt {
            guard_expr: self.guard_expr,
            reads_vars: self.reads_vars,
            writes_vars: self.writes_vars,
            metadata: self.metadata,
            custom: f(self.custom),
        }
    }
}

// `VariableAccess<String>` reads `reads_vars`/`writes_vars` verbatim; opaque
// text in `guard_expr` is not parsed, so callers must declare variables
// referenced only inside `guard_expr` in `reads_vars`/`writes_vars`.
impl<TE> crate::net::VariableAccess<String> for UniversalTransitionExt<TE> {
    fn read_vars(&self) -> Vec<String> {
        self.reads_vars.clone()
    }

    fn write_vars(&self) -> Vec<String> {
        self.writes_vars.clone()
    }
}

/// Arc extension payload carried by [`UniversalSchema`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UniversalArcExt<AE = ()> {
    /// Extensible key-value metadata for lossless round-trips and codecs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Caller-defined strongly-typed extension payload (`()` by default).
    pub custom: AE,
}

impl<AE: Default> Default for UniversalArcExt<AE> {
    fn default() -> Self {
        Self::with_custom(AE::default())
    }
}

impl<AE> UniversalArcExt<AE> {
    /// Construct an arc extension carrying `custom`.
    pub fn with_custom(custom: AE) -> Self {
        Self {
            metadata: BTreeMap::new(),
            custom,
        }
    }

    /// Transform the custom payload `AE -> AE2`, preserving metadata.
    pub fn map_custom<AE2>(self, f: impl FnOnce(AE) -> AE2) -> UniversalArcExt<AE2> {
        UniversalArcExt {
            metadata: self.metadata,
            custom: f(self.custom),
        }
    }
}

/// Schema marker for UniPN's universal interchangeable Petri-net IR.
#[allow(clippy::type_complexity)]
pub struct UniversalSchema<PL = String, TL = String, PE = (), TE = (), AE = ()>(
    PhantomData<fn() -> (PL, TL, PE, TE, AE)>,
);

impl<PL, TL, PE, TE, AE> NetSchema for UniversalSchema<PL, TL, PE, TE, AE> {
    type Token = TokenInit;

    type PlaceLabel = PL;
    type Capacity = BoundedCapacity;
    type PlaceExt = UniversalPlaceExt<PE>;

    type TransitionLabel = TL;
    type Priority = i32;
    type Timing = Option<TimingSpec>;
    type Guard = Option<BoolExpr>;
    type Update = Option<VarUpdate>;
    type TransitionExt = UniversalTransitionExt<TE>;

    type ArcTiming = Option<ArcTiming>;
    type ArcInscription = Option<ArcDataSpec>;
    type ArcExt = UniversalArcExt<AE>;
}

/// The universal Petri-net graph over [`UniversalSchema`].
pub type UniversalNet<PL = String, TL = String, PE = (), TE = (), AE = ()> =
    Net<UniversalSchema<PL, TL, PE, TE, AE>>;

/// Place node alias for [`UniversalNet`].
pub type UniversalPlace<PL = String, TL = String, PE = (), TE = (), AE = ()> =
    Place<UniversalSchema<PL, TL, PE, TE, AE>>;

/// Transition node alias for [`UniversalNet`].
pub type UniversalTransition<PL = String, TL = String, PE = (), TE = (), AE = ()> =
    Transition<UniversalSchema<PL, TL, PE, TE, AE>>;

/// Arc alias for [`UniversalNet`].
pub type UniversalArc<PL = String, TL = String, PE = (), TE = (), AE = ()> =
    Arc<UniversalSchema<PL, TL, PE, TE, AE>>;

impl<PL, TL, PE, TE, AE> UniversalTransition<PL, TL, PE, TE, AE> {
    /// Return `None` when `self.label.is_silent()` and `Some(&self.label)` otherwise.
    pub fn observable_label(&self) -> Option<&TL>
    where
        TL: NodeLabel,
    {
        (!self.label.is_silent()).then_some(&self.label)
    }

    /// Extract a [`TransitionDataSpec`] snapshot if any data fields are populated.
    pub fn data_spec(&self) -> Option<TransitionDataSpec> {
        if self.guard.is_none() && self.update.is_none() && !self.ext.has_data() {
            return None;
        }
        Some(TransitionDataSpec {
            guard: self.guard.clone(),
            guard_expr: self.ext.guard_expr.clone(),
            update: self.update.clone(),
            reads_vars: self.ext.reads_vars.clone(),
            writes_vars: self.ext.writes_vars.clone(),
        })
    }

    /// Replace all data fields on this transition from `spec`.
    pub fn set_data_spec(&mut self, spec: TransitionDataSpec) {
        self.guard = spec.guard;
        self.update = spec.update;
        self.ext.guard_expr = spec.guard_expr;
        self.ext.reads_vars = spec.reads_vars;
        self.ext.writes_vars = spec.writes_vars;
    }

    /// Clear all data fields on this transition.
    pub fn clear_data_spec(&mut self) {
        self.guard = None;
        self.update = None;
        self.ext.guard_expr = None;
        self.ext.reads_vars.clear();
        self.ext.writes_vars.clear();
    }

    /// Whether any data field (`guard`, `update`, `guard_expr`, `reads_vars`, `writes_vars`) is set.
    pub fn has_data(&self) -> bool {
        self.guard.is_some() || self.update.is_some() || self.ext.has_data()
    }

    /// Whether `guard` or `update` references a symbolic [`Expr::Param`].
    pub fn has_data_params(&self) -> bool {
        self.guard.as_ref().is_some_and(BoolExpr::has_params)
            || self
                .update
                .as_ref()
                .is_some_and(|u| u.values().any(Expr::has_params))
    }

    /// Assign `timing` and synchronize `priority` from [`Distribution::Immediate`]
    /// when `self.priority` is still `0`.
    pub fn set_timing(&mut self, timing: TimingSpec) {
        if self.priority == 0
            && let Some(Distribution::Immediate { priority, .. }) = timing.distribution
        {
            self.priority = priority;
        }
        self.timing = Some(timing);
    }
}

/// Self-contained universal model: net structure, unified initial marking
/// ([`TokenInit`]), active [`UnipnProfile`], optional [`DataStoreSpec`],
/// optional [`ParamSpec`], and accumulated [`DegradationReport`].
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "PL: Serialize, TL: Serialize, PE: Serialize, TE: Serialize, AE: Serialize",
    deserialize = "PL: Deserialize<'de>, TL: Deserialize<'de>, PE: Deserialize<'de>, TE: Deserialize<'de>, AE: Deserialize<'de>",
))]
pub struct UniversalModel<PL = String, TL = String, PE = (), TE = (), AE = ()> {
    pub net: UniversalNet<PL, TL, PE, TE, AE>,
    pub initial: Marking<TokenInit>,
    pub profiles: UnipnProfile,
    #[serde(default, skip_serializing_if = "DataStoreSpec::is_empty")]
    pub data_store: DataStoreSpec,
    #[serde(default, skip_serializing_if = "ParamSpec::is_empty")]
    pub param_spec: ParamSpec,
    #[serde(default)]
    pub degradations: DegradationReport,
}

impl<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone> Clone
    for UniversalModel<PL, TL, PE, TE, AE>
{
    fn clone(&self) -> Self {
        Self {
            net: self.net.clone(),
            initial: self.initial.clone(),
            profiles: self.profiles,
            data_store: self.data_store.clone(),
            param_spec: self.param_spec.clone(),
            degradations: self.degradations.clone(),
        }
    }
}

impl<PL: fmt::Debug, TL: fmt::Debug, PE: fmt::Debug, TE: fmt::Debug, AE: fmt::Debug> fmt::Debug
    for UniversalModel<PL, TL, PE, TE, AE>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UniversalModel")
            .field("net", &self.net)
            .field("initial", &self.initial)
            .field("profiles", &self.profiles)
            .field("data_store", &self.data_store)
            .field("param_spec", &self.param_spec)
            .field("degradations", &self.degradations)
            .finish()
    }
}

impl<PL: PartialEq, TL: PartialEq, PE: PartialEq, TE: PartialEq, AE: PartialEq> PartialEq
    for UniversalModel<PL, TL, PE, TE, AE>
{
    fn eq(&self, other: &Self) -> bool {
        self.net == other.net
            && self.initial == other.initial
            && self.profiles == other.profiles
            && self.data_store == other.data_store
            && self.param_spec == other.param_spec
            && self.degradations == other.degradations
    }
}

impl<PL: NodeLabel, TL: NodeLabel, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Create a model from `net` and `initial`, inferring active profile flags.
    pub fn new(
        net: UniversalNet<PL, TL, PE, TE, AE>,
        initial: impl Into<Marking<TokenInit>>,
    ) -> Self {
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

    /// Attach an initial [`DataStoreSpec`] and union any inferred flags.
    pub fn with_data_store(mut self, store: DataStoreSpec) -> Self {
        let inferred =
            Self::infer_profile_with_store(&self.net, &self.initial, &store, &self.param_spec);
        self.profiles |= inferred;
        self.data_store = store;
        self
    }

    /// Attach a [`ParamSpec`] and union any inferred flags.
    pub fn with_param_spec(mut self, spec: ParamSpec) -> Self {
        let inferred =
            Self::infer_profile_with_store(&self.net, &self.initial, &self.data_store, &spec);
        self.profiles |= inferred;
        self.param_spec = spec;
        self
    }

    /// Project a custom-labeled/extended model into `UniversalModel<String, String>`
    /// by converting labels via [`NodeLabel::display_label`] and dropping custom extensions.
    pub fn erase_labels(&self) -> UniversalModel<String, String> {
        let places = self
            .net
            .places
            .iter()
            .map(|p| {
                Place::from_parts(
                    p.id,
                    p.name.clone(),
                    p.label.display_label().into_owned(),
                    p.capacity,
                    UniversalPlaceExt {
                        color_sort: p.ext.color_sort.clone(),
                        metadata: p.ext.metadata.clone(),
                        custom: (),
                    },
                )
            })
            .collect();
        let transitions = self
            .net
            .transitions
            .iter()
            .map(|t| {
                Transition::from_parts(
                    t.id,
                    t.name.clone(),
                    t.label.display_label().into_owned(),
                    t.priority,
                    t.timing.clone(),
                    t.guard.clone(),
                    t.update.clone(),
                    UniversalTransitionExt {
                        guard_expr: t.ext.guard_expr.clone(),
                        reads_vars: t.ext.reads_vars.clone(),
                        writes_vars: t.ext.writes_vars.clone(),
                        metadata: t.ext.metadata.clone(),
                        custom: (),
                    },
                )
            })
            .collect();
        let arcs = self
            .net
            .arcs()
            .iter()
            .map(|a| {
                Arc::from_parts(
                    a.place,
                    a.transition,
                    a.direction,
                    a.weight,
                    a.timing,
                    a.inscription.clone(),
                    UniversalArcExt {
                        metadata: a.ext.metadata.clone(),
                        custom: (),
                    },
                )
            })
            .collect();
        UniversalModel {
            net: UniversalNet::from_parts(places, transitions, arcs),
            initial: self.initial.clone(),
            profiles: self.profiles,
            data_store: self.data_store.clone(),
            param_spec: self.param_spec.clone(),
            degradations: self.degradations.clone(),
        }
    }

    /// Infer the feature flags actually used by `net`.
    pub fn infer_profile(net: &UniversalNet<PL, TL, PE, TE, AE>) -> UnipnProfile {
        Self::infer_profile_with_store(
            net,
            &Marking::new(Vec::new()),
            &DataStoreSpec::default(),
            &ParamSpec::default(),
        )
    }

    /// Infer the feature flags actually used by `net`, `initial`, `store`, and `param_spec`.
    pub fn infer_profile_with_store(
        net: &UniversalNet<PL, TL, PE, TE, AE>,
        initial: &Marking<TokenInit>,
        store: &DataStoreSpec,
        param_spec: &ParamSpec,
    ) -> UnipnProfile {
        let mut profile = UnipnProfile::PT;

        let has_labels = net.places.iter().any(|p| !p.label.is_silent())
            || net.transitions.iter().any(|t| !t.label.is_silent());
        if has_labels {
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

        if net.transitions.iter().any(|t| t.priority != 0) {
            profile.insert(ProfileFlag::Priority);
        }

        if net.transitions.iter().any(|t| t.timing.is_some()) {
            profile.insert(ProfileFlag::Time);
        }

        if net
            .transitions
            .iter()
            .any(|t| t.timing.as_ref().is_some_and(|ts| ts.distribution.is_some()))
        {
            profile.insert(ProfileFlag::Time);
            profile.insert(ProfileFlag::Stochastic);
        }

        if net
            .arcs()
            .iter()
            .any(|a| a.timing.as_ref().is_some_and(|at| at.age_interval.is_some()))
        {
            profile.insert(ProfileFlag::ArcTime);
        }

        let has_color = net
            .places
            .iter()
            .any(|p| p.ext.color_sort.as_ref().is_some_and(ColorSort::is_colored))
            || net
                .arcs()
                .iter()
                .any(|a| a.inscription.as_ref().is_some_and(ArcDataSpec::has_color))
            || initial.0.iter().any(TokenInit::has_colored_tokens);
        if has_color {
            profile.insert(ProfileFlag::Color);
        }

        let has_data = net.transitions.iter().any(UniversalTransition::has_data)
            || net
                .arcs()
                .iter()
                .any(|a| a.inscription.as_ref().is_some_and(ArcDataSpec::has_data))
            || store.has_data();
        if has_data {
            profile.insert(ProfileFlag::Data);
        }

        let has_params = !param_spec.is_empty()
            || initial.0.iter().any(TokenInit::has_params)
            || net.transitions.iter().any(|t| {
                t.timing
                    .as_ref()
                    .and_then(|ts| ts.param_interval.as_ref())
                    .is_some_and(|pi| pi.has_params())
                    || t.has_data_params()
            })
            || net
                .arcs()
                .iter()
                .any(|a| a.inscription.as_ref().is_some_and(ArcDataSpec::has_params));
        if has_params {
            profile.insert(ProfileFlag::Parametric);
        }

        profile
    }
}

impl UniversalModel<String, String> {
    /// Lift any custom [`Net<S>`] schema into a standard `UniversalModel<String, String>`
    /// (for example to export a custom schema via external codecs).
    #[allow(clippy::too_many_arguments)]
    pub fn lift_from<S: NetSchema>(
        net: &Net<S>,
        initial: &Marking<S::Token>,
        map_place_label: impl Fn(&S::PlaceLabel) -> String,
        map_trans_label: impl Fn(&S::TransitionLabel) -> String,
        map_capacity: impl Fn(&S::Capacity) -> BoundedCapacity,
        map_priority: impl Fn(&S::Priority) -> i32,
        map_timing: impl Fn(&S::Timing) -> Option<TimingSpec>,
    ) -> Self {
        let places = net
            .places
            .iter()
            .map(|p| {
                Place::from_parts(
                    p.id,
                    p.name.clone(),
                    map_place_label(&p.label),
                    map_capacity(&p.capacity),
                    UniversalPlaceExt::default(),
                )
            })
            .collect();
        let transitions = net
            .transitions
            .iter()
            .map(|t| {
                Transition::from_parts(
                    t.id,
                    t.name.clone(),
                    map_trans_label(&t.label),
                    map_priority(&t.priority),
                    map_timing(&t.timing),
                    None,
                    None,
                    UniversalTransitionExt::default(),
                )
            })
            .collect();
        let arcs = net
            .arcs()
            .iter()
            .map(|a| {
                Arc::from_parts(
                    a.place,
                    a.transition,
                    a.direction,
                    a.weight,
                    None,
                    None,
                    UniversalArcExt::default(),
                )
            })
            .collect();
        let init_slots = initial
            .0
            .iter()
            .map(|slot| TokenInit::Count(slot.token_count().unwrap_or(0)))
            .collect();
        Self::new(
            UniversalNet::from_parts(places, transitions, arcs),
            Marking::new(init_slots),
        )
    }
}

/// Extensible schema-lifting trait converting any custom [`Net<S>`] and its
/// initial marking into a [`UniversalModel`] while preserving guards, updates,
/// arc inscriptions, node extensions, data stores, and parameters.
pub trait LiftToUniversal<S: NetSchema> {
    type PlaceLabel: NodeLabel;
    type TransitionLabel: NodeLabel;
    type PlaceExt: Default;
    type TransitionExt: Default;
    type ArcExt: Default;

    /// Map a place's domain label.
    fn place_label(&self, place: &Place<S>) -> Self::PlaceLabel;

    /// Map a transition's domain label.
    fn transition_label(&self, transition: &Transition<S>) -> Self::TransitionLabel;

    /// Map a place's capacity bound and overflow policy.
    fn place_capacity(&self, _place: &Place<S>) -> BoundedCapacity {
        BoundedCapacity::unbounded()
    }

    /// Map a place's extension metadata (color sort, key-value metadata, custom payload).
    fn place_ext(&self, _place: &Place<S>) -> UniversalPlaceExt<Self::PlaceExt> {
        UniversalPlaceExt::default()
    }

    /// Map a place's initial token slot into [`TokenInit`].
    fn initial_token(&self, _place: &Place<S>, slot: &S::Token) -> TokenInit {
        TokenInit::Count(slot.token_count().unwrap_or(0))
    }

    /// Map a transition's static preemption priority.
    fn transition_priority(&self, _transition: &Transition<S>) -> i32 {
        0
    }

    /// Map a transition's timing/stochastic specification.
    fn transition_timing(&self, _transition: &Transition<S>) -> Option<TimingSpec> {
        None
    }

    /// Map a transition's guard predicate.
    fn transition_guard(&self, _transition: &Transition<S>) -> Option<BoolExpr> {
        None
    }

    /// Map a transition's variable update map.
    fn transition_update(&self, _transition: &Transition<S>) -> Option<VarUpdate> {
        None
    }

    /// Map a transition's extension metadata (guard text, read/write sets, custom payload).
    fn transition_ext(&self, _transition: &Transition<S>) -> UniversalTransitionExt<Self::TransitionExt> {
        UniversalTransitionExt::default()
    }

    /// Map an arc's timing specification.
    fn arc_timing(&self, _arc: &Arc<S>) -> Option<ArcTiming> {
        None
    }

    /// Map an arc's color/data inscription.
    fn arc_inscription(&self, _arc: &Arc<S>) -> Option<ArcDataSpec> {
        None
    }

    /// Map an arc's extension metadata.
    fn arc_ext(&self, _arc: &Arc<S>) -> UniversalArcExt<Self::ArcExt> {
        UniversalArcExt::default()
    }

    /// Provide an initial [`DataStoreSpec`] for the lifted model.
    fn data_store(&self) -> DataStoreSpec {
        DataStoreSpec::default()
    }

    /// Provide a [`ParamSpec`] for the lifted model.
    fn param_spec(&self) -> ParamSpec {
        ParamSpec::default()
    }
}

impl<PL: NodeLabel, TL: NodeLabel, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Losslessly lift any custom [`Net<S>`] into a [`UniversalModel`] using a
    /// caller-supplied [`LiftToUniversal`] adapter, automatically inferring all
    /// active [`UnipnProfile`] flags.
    pub fn lift_with<S, L>(net: &Net<S>, initial: &Marking<S::Token>, lifter: &L) -> Self
    where
        S: NetSchema,
        L: LiftToUniversal<
                S,
                PlaceLabel = PL,
                TransitionLabel = TL,
                PlaceExt = PE,
                TransitionExt = TE,
                ArcExt = AE,
            >,
    {
        let places = net
            .places
            .iter()
            .map(|p| {
                Place::from_parts(
                    p.id,
                    p.name.clone(),
                    lifter.place_label(p),
                    lifter.place_capacity(p),
                    lifter.place_ext(p),
                )
            })
            .collect();
        let transitions = net
            .transitions
            .iter()
            .map(|t| {
                Transition::from_parts(
                    t.id,
                    t.name.clone(),
                    lifter.transition_label(t),
                    lifter.transition_priority(t),
                    lifter.transition_timing(t),
                    lifter.transition_guard(t),
                    lifter.transition_update(t),
                    lifter.transition_ext(t),
                )
            })
            .collect();
        let arcs = net
            .arcs()
            .iter()
            .map(|a| {
                Arc::from_parts(
                    a.place,
                    a.transition,
                    a.direction,
                    a.weight,
                    lifter.arc_timing(a),
                    lifter.arc_inscription(a),
                    lifter.arc_ext(a),
                )
            })
            .collect();
        let init_slots = initial
            .0
            .iter()
            .enumerate()
            .map(|(idx, slot)| match net.places.get(idx) {
                Some(p) => lifter.initial_token(p, slot),
                None => TokenInit::Count(slot.token_count().unwrap_or(0)),
            })
            .collect();
        let mut model = Self::new(
            UniversalNet::from_parts(places, transitions, arcs),
            Marking::new(init_slots),
        );
        let store = lifter.data_store();
        if !store.is_empty() {
            model = model.with_data_store(store);
        }
        let params = lifter.param_spec();
        if !params.is_empty() {
            model = model.with_param_spec(params);
        }
        model
    }
}

impl<PL, TL, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Create a model with an explicit [`UnipnProfile`].
    pub fn with_profiles(
        net: UniversalNet<PL, TL, PE, TE, AE>,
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

    /// Map place and transition labels by reference while preserving extensions.
    pub fn map_labels<PL2, TL2>(
        &self,
        mut map_place: impl FnMut(&PL) -> PL2,
        mut map_trans: impl FnMut(&TL) -> TL2,
    ) -> UniversalModel<PL2, TL2, PE, TE, AE>
    where
        PE: Clone,
        TE: Clone,
        AE: Clone,
    {
        let places = self
            .net
            .places
            .iter()
            .map(|p| {
                Place::from_parts(
                    p.id,
                    p.name.clone(),
                    map_place(&p.label),
                    p.capacity,
                    p.ext.clone(),
                )
            })
            .collect();
        let transitions = self
            .net
            .transitions
            .iter()
            .map(|t| {
                Transition::from_parts(
                    t.id,
                    t.name.clone(),
                    map_trans(&t.label),
                    t.priority,
                    t.timing.clone(),
                    t.guard.clone(),
                    t.update.clone(),
                    t.ext.clone(),
                )
            })
            .collect();
        let arcs = self
            .net
            .arcs()
            .iter()
            .map(|a| {
                Arc::from_parts(
                    a.place,
                    a.transition,
                    a.direction,
                    a.weight,
                    a.timing,
                    a.inscription.clone(),
                    a.ext.clone(),
                )
            })
            .collect();
        UniversalModel {
            net: UniversalNet::from_parts(places, transitions, arcs),
            initial: self.initial.clone(),
            profiles: self.profiles,
            data_store: self.data_store.clone(),
            param_spec: self.param_spec.clone(),
            degradations: self.degradations.clone(),
        }
    }

    /// Consume `self` and transform place/transition labels in place.
    pub fn into_mapped_labels<PL2, TL2>(
        self,
        mut map_place: impl FnMut(PL) -> PL2,
        mut map_trans: impl FnMut(TL) -> TL2,
    ) -> UniversalModel<PL2, TL2, PE, TE, AE> {
        let (places, transitions, arcs) = self.net.into_parts();
        let places = places
            .into_iter()
            .map(|p| Place::from_parts(p.id, p.name, map_place(p.label), p.capacity, p.ext))
            .collect();
        let transitions = transitions
            .into_iter()
            .map(|t| {
                Transition::from_parts(
                    t.id,
                    t.name,
                    map_trans(t.label),
                    t.priority,
                    t.timing,
                    t.guard,
                    t.update,
                    t.ext,
                )
            })
            .collect();
        let arcs = arcs
            .into_iter()
            .map(|a| {
                Arc::from_parts(
                    a.place,
                    a.transition,
                    a.direction,
                    a.weight,
                    a.timing,
                    a.inscription,
                    a.ext,
                )
            })
            .collect();
        UniversalModel {
            net: UniversalNet::from_parts(places, transitions, arcs),
            initial: self.initial,
            profiles: self.profiles,
            data_store: self.data_store,
            param_spec: self.param_spec,
            degradations: self.degradations,
        }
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
            let Some(data) = &arc.inscription else {
                continue;
            };
            let is_non_uniform = if arc.direction == ArcDir::Input {
                if !data.input_patterns.is_empty() {
                    let sum: Option<usize> = data.input_patterns.iter().try_fold(0usize, |acc, t| {
                        match t.multiplicity {
                            Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) if n > 0 => {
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
                        Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) if n > 0 => {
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

    /// Select the canonical execution strategy matching this model's active profile flags.
    pub fn recommended_execution_mode(&self) -> ExecutionMode {
        let has_ho = self.profiles.has_color_or_data();
        #[cfg(feature = "timed")]
        if self.profiles.has_timing() {
            return if has_ho {
                ExecutionMode::TimedHigherOrder
            } else {
                ExecutionMode::TimedLpn
            };
        }
        if has_ho {
            ExecutionMode::HigherOrder
        } else if self.profiles.has_priority() {
            ExecutionMode::PriorityLpn
        } else {
            ExecutionMode::DiscreteLpn
        }
    }

    /// Explore this model's discrete LPN transition system with any pluggable
    /// [`StateExplorer`](crate::analysis::StateExplorer).
    pub fn explore_lpn_with<E>(&self, explorer: &E) -> Result<E::Graph, E::Error>
    where
        E: crate::analysis::StateExplorer<UniversalNet<PL, TL, PE, TE, AE>>,
    {
        let initial = self
            .initial_count_marking()
            .unwrap_or_else(|| Marking::new(vec![0; self.net.num_places()]));
        explorer.explore(&self.net, initial)
    }

    /// Explore this model's higher-order (DPN / CPN) transition system with any
    /// pluggable [`StateExplorer`](crate::analysis::StateExplorer).
    pub fn explore_higher_order_with<'a, E>(
        &'a self,
        mut ho_cfg: super::exec_hlpn::HigherOrderConfig,
        explorer: &E,
    ) -> Result<Result<E::Graph, E::Error>, super::exec_hlpn::HigherOrderError>
    where
        E: crate::analysis::StateExplorer<
            super::exec_hlpn::HigherOrderNetView<'a, PL, TL, PE, TE, AE>,
        >,
    {
        ho_cfg.enforce_priority |= self.profiles.has_priority();
        let view = super::exec_hlpn::HigherOrderNetView::new(self, ho_cfg)?;
        let initial = super::exec_hlpn::HigherOrderState::from_model(self)?;
        Ok(explorer.explore(&view, initial))
    }
}

/// Recommended execution formalism inferred from a [`UniversalModel`]'s profile flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExecutionMode {
    DiscreteLpn,
    PriorityLpn,
    HigherOrder,
    #[cfg(feature = "timed")]
    TimedLpn,
    #[cfg(feature = "timed")]
    TimedHigherOrder,
}

/// Generic builder alias for constructing a [`UniversalModel<PL, TL, PE, TE, AE>`].
pub type GenericUniversalBuilder<PL, TL, PE = (), TE = (), AE = ()> =
    NetBuilder<UniversalSchema<PL, TL, PE, TE, AE>>;

/// String-labeled builder alias for constructing a [`UniversalModel`].
pub type UniversalBuilder = GenericUniversalBuilder<String, String>;

impl<PL, TL, PE: Default, TE: Default, AE: Default> GenericUniversalBuilder<PL, TL, PE, TE, AE> {
    /// Add a place holding `tokens` ordinary black-dot tokens with explicit `label`.
    pub fn add_marked_place(
        &mut self,
        name: impl Into<String>,
        label: PL,
        tokens: usize,
    ) -> PlaceId {
        self.add_place_with(
            name,
            label,
            BoundedCapacity::unbounded(),
            UniversalPlaceExt::default(),
            TokenInit::Count(tokens),
        )
    }

    /// Add a place initialized with a concrete typed/numeric [`TokenBag<DataVal>`].
    pub fn add_bag_place(
        &mut self,
        name: impl Into<String>,
        label: PL,
        bag: TokenBag<DataVal>,
    ) -> PlaceId {
        self.add_place_with(
            name,
            label,
            BoundedCapacity::unbounded(),
            UniversalPlaceExt::default(),
            TokenInit::Bag(bag),
        )
    }

    /// Add a place initialized with a symbolic token-count expression.
    pub fn add_symbolic_place(
        &mut self,
        name: impl Into<String>,
        label: PL,
        count: Expr,
    ) -> PlaceId {
        self.add_place_with(
            name,
            label,
            BoundedCapacity::unbounded(),
            UniversalPlaceExt::default(),
            TokenInit::Symbolic(count),
        )
    }

    /// Add a transition carrying `label` and default priority/timing/data.
    pub fn add_transition_labeled(&mut self, name: impl Into<String>, label: TL) -> TransitionId {
        self.add_transition_with(
            name,
            label,
            0,
            None,
            None,
            None,
            UniversalTransitionExt::default(),
        )
    }

    /// Add a weighted input arc carrying a token `age` interval.
    pub fn add_timed_input(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        weight: usize,
        age: Interval,
    ) {
        self.add_arc_with(
            place,
            transition,
            ArcDir::Input,
            weight,
            Some(ArcTiming::age(age)),
            None,
            UniversalArcExt::default(),
        );
    }

    /// Add a weighted input arc guarded by a three-valued [`BoolExpr`].
    pub fn add_guarded_input(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        weight: usize,
        guard: BoolExpr,
    ) {
        self.add_arc_with(
            place,
            transition,
            ArcDir::Input,
            weight,
            None,
            Some(ArcDataSpec::guard(guard)),
            UniversalArcExt::default(),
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
        self.add_arc_with(
            place,
            transition,
            ArcDir::Output,
            weight,
            None,
            Some(ArcDataSpec::update(update)),
            UniversalArcExt::default(),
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
        self.add_arc_with(
            place,
            transition,
            direction,
            weight,
            None,
            Some(ArcDataSpec::arc_expr(arc_expr)),
            UniversalArcExt::default(),
        );
    }

    /// Add a directed arc carrying a structured [`ArcDataSpec`].
    pub fn add_data_arc(
        &mut self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
        weight: usize,
        data: ArcDataSpec,
    ) {
        self.add_arc_with(
            place,
            transition,
            direction,
            weight,
            None,
            Some(data),
            UniversalArcExt::default(),
        );
    }
}

impl<PL, TL, PE, TE, AE> GenericUniversalBuilder<PL, TL, PE, TE, AE> {
    /// Overwrite the initial token count of `place`.
    pub fn set_initial_tokens(&mut self, place: PlaceId, tokens: usize) {
        let _ = self.set_initial_slot(place, TokenInit::Count(tokens));
    }

    /// Return a copy of the initial [`TokenInit`] marking.
    pub fn initial_marking(&self) -> Marking<TokenInit> {
        self.initial_slots()
    }

    /// Populate data fields (`guard`, `update`, `guard_expr`, `reads_vars`, `writes_vars`)
    /// on an existing transition.
    pub fn set_transition_data(&mut self, transition: TransitionId, spec: TransitionDataSpec) {
        if let Some(t) = self.transition_mut(transition) {
            t.set_data_spec(spec);
        }
    }

    /// Finish construction and return a [`UniversalModel`] with inferred profiles.
    pub fn build_model(self) -> UniversalModel<PL, TL, PE, TE, AE>
    where
        PL: NodeLabel,
        TL: NodeLabel,
    {
        let (net, initial, ()) = self.into_parts();
        UniversalModel::new(net, initial)
    }
}

impl UniversalBuilder {
    /// Add a labeled, unbounded place holding `tokens`.
    pub fn add_labeled_place(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        tokens: usize,
    ) -> PlaceId {
        self.add_marked_place(name, label.into(), tokens)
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
        self.add_place_with(
            name,
            label.into(),
            BoundedCapacity::new(Some(capacity), policy),
            UniversalPlaceExt::default(),
            TokenInit::Count(tokens),
        )
    }

    /// Add a labeled, unbounded place carrying a [`ColorSort`] holding `tokens`.
    pub fn add_colored_place(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        tokens: usize,
        sort: ColorSort,
    ) -> PlaceId {
        self.add_place_with(
            name,
            label.into(),
            BoundedCapacity::unbounded(),
            UniversalPlaceExt::default().with_color_sort(sort),
            TokenInit::Count(tokens),
        )
    }

    /// Add a labeled transition with priority `0`.
    pub fn add_labeled_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
    ) -> TransitionId {
        self.add_transition_labeled(name, label.into())
    }

    /// Add a labeled transition with an explicit static `priority`.
    pub fn add_priority_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        priority: i32,
    ) -> TransitionId {
        self.add_transition_with(
            name,
            label.into(),
            priority,
            None,
            None,
            None,
            UniversalTransitionExt::default(),
        )
    }

    /// Add a labeled transition carrying a GTSPN [`TimingSpec`].
    pub fn add_timed_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        timing: TimingSpec,
    ) -> TransitionId {
        let mut priority = 0;
        if let Some(Distribution::Immediate { priority: p, .. }) = timing.distribution {
            priority = p;
        }
        self.add_transition_with(
            name,
            label.into(),
            priority,
            Some(timing),
            None,
            None,
            UniversalTransitionExt::default(),
        )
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
        Ok(self.add_transition_with(
            name,
            label.into(),
            priority,
            Some(timing),
            None,
            None,
            UniversalTransitionExt::default(),
        ))
    }

    /// Add a labeled transition carrying a [`TransitionDataSpec`].
    pub fn add_data_transition(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        data: TransitionDataSpec,
    ) -> TransitionId {
        self.add_transition_with(
            name,
            label.into(),
            0,
            None,
            data.guard,
            data.update,
            UniversalTransitionExt {
                guard_expr: data.guard_expr,
                reads_vars: data.reads_vars,
                writes_vars: data.writes_vars,
                metadata: BTreeMap::new(),
                custom: (),
            },
        )
    }
}
