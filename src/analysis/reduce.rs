//! Pluggable property-preserving structural Petri-net reduction traits.
//!
//! [`NetReducer<S>`] abstracts structural net reductions over any
//! [`Net<S>`] behind a uniform contract accepting a [`PreservedSet`] of
//! observable places and transitions.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::net::{
    Arc, ArcDir, Marking, Net, NetSchema, NodeLabel, Place, PlaceId, Transition, TransitionId,
};
use crate::universal::{ProfileFlag, UnipnProfile, UniversalModel, UniversalSchema};

/// Places and transitions that a [`NetReducer`] must preserve verbatim because
/// downstream detectors, temporal formulas, or provenance checks observe them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreservedSet {
    pub places: BTreeSet<PlaceId>,
    pub transitions: BTreeSet<TransitionId>,
}

impl PreservedSet {
    /// Create an empty preservation set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Protect `place` from elimination or fusion.
    pub fn preserve_place(&mut self, place: PlaceId) {
        self.places.insert(place);
    }

    /// Protect `transition` from elimination or fusion.
    pub fn preserve_transition(&mut self, transition: TransitionId) {
        self.transitions.insert(transition);
    }

    /// Whether `place` is protected.
    pub fn is_place_preserved(&self, place: PlaceId) -> bool {
        self.places.contains(&place)
    }

    /// Whether `transition` is protected.
    pub fn is_transition_preserved(&self, transition: TransitionId) -> bool {
        self.transitions.contains(&transition)
    }
}

/// Output of a [`NetReducer`] pass over a [`Net<S>`] and initial marking.
pub struct ReductionOutput<S: NetSchema> {
    pub net: Net<S>,
    pub initial: Marking<S::Token>,
    /// Index mapping from original place index to reduced [`PlaceId`] (`None` if eliminated).
    pub place_map: Vec<Option<PlaceId>>,
    /// Index mapping from original transition index to reduced [`TransitionId`] (`None` if eliminated).
    pub transition_map: Vec<Option<TransitionId>>,
    pub removed_places: usize,
    pub removed_transitions: usize,
}

impl<S: NetSchema> std::fmt::Debug for ReductionOutput<S>
where
    Net<S>: std::fmt::Debug,
    S::Token: std::fmt::Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReductionOutput")
            .field("net", &self.net)
            .field("initial", &self.initial)
            .field("place_map", &self.place_map)
            .field("transition_map", &self.transition_map)
            .field("removed_places", &self.removed_places)
            .field("removed_transitions", &self.removed_transitions)
            .finish()
    }
}

impl<S: NetSchema> Clone for ReductionOutput<S>
where
    Net<S>: Clone,
    S::Token: Clone,
{
    fn clone(&self) -> Self {
        Self {
            net: self.net.clone(),
            initial: self.initial.clone(),
            place_map: self.place_map.clone(),
            transition_map: self.transition_map.clone(),
            removed_places: self.removed_places,
            removed_transitions: self.removed_transitions,
        }
    }
}

impl<S: NetSchema> PartialEq for ReductionOutput<S>
where
    Net<S>: PartialEq,
    S::Token: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.net == other.net
            && self.initial == other.initial
            && self.place_map == other.place_map
            && self.transition_map == other.transition_map
            && self.removed_places == other.removed_places
            && self.removed_transitions == other.removed_transitions
    }
}

/// Pluggable structural Petri-net reducer operating on any schema-generic [`Net<S>`].
pub trait NetReducer<S: NetSchema> {
    /// Reduce `net` and `initial` while preserving every element in `preserved`.
    fn reduce(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        preserved: &PreservedSet,
    ) -> ReductionOutput<S>;
}

/// No-op [`NetReducer`] returning an unmodified clone with identity mappings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdentityReducer;

impl<S: NetSchema> NetReducer<S> for IdentityReducer
where
    Net<S>: Clone,
    S::Token: Clone,
{
    fn reduce(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        _preserved: &PreservedSet,
    ) -> ReductionOutput<S> {
        let place_map = (0..net.num_places()).map(|i| Some(PlaceId(i))).collect();
        let transition_map = (0..net.num_transitions())
            .map(|i| Some(TransitionId(i)))
            .collect();
        ReductionOutput {
            net: net.clone(),
            initial: initial.clone(),
            place_map,
            transition_map,
            removed_places: 0,
            removed_transitions: 0,
        }
    }
}

/// Result of applying a [`NetReducer`] or [`ModelReducer`] to a [`UniversalModel`].
#[derive(Clone, Debug, PartialEq)]
pub struct ModelReduction<PL = String, TL = String, PE = (), TE = (), AE = ()> {
    pub model: UniversalModel<PL, TL, PE, TE, AE>,
    pub place_map: Vec<Option<PlaceId>>,
    pub transition_map: Vec<Option<TransitionId>>,
    pub removed_places: usize,
    pub removed_transitions: usize,
}

impl<PL, TL, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Apply any [`NetReducer`] to this model, remapping symbolic place
    /// capacities and returning the reduced [`UniversalModel`] plus node maps.
    pub fn reduce_with<R>(
        &self,
        reducer: &R,
        preserved: &PreservedSet,
    ) -> ModelReduction<PL, TL, PE, TE, AE>
    where
        R: NetReducer<UniversalSchema<PL, TL, PE, TE, AE>>,
    {
        let out = reducer.reduce(&self.net, &self.initial, preserved);
        let mut param_spec = self.param_spec.clone();
        if !param_spec.symbolic_capacities.is_empty() {
            let old = std::mem::take(&mut param_spec.symbolic_capacities);
            for (old_p, expr) in old {
                if let Some(Some(new_p)) = out.place_map.get(old_p.index()) {
                    param_spec.symbolic_capacities.insert(*new_p, expr);
                }
            }
        }
        let model = UniversalModel {
            net: out.net,
            initial: out.initial,
            profiles: self.profiles,
            data_store: self.data_store.clone(),
            param_spec,
            degradations: self.degradations.clone(),
        };
        ModelReduction {
            model,
            place_map: out.place_map,
            transition_map: out.transition_map,
            removed_places: out.removed_places,
            removed_transitions: out.removed_transitions,
        }
    }

    /// Apply a profile-aware [`ModelReducer`] to this model.
    pub fn reduce_model_with<R: ModelReducer<PL, TL, PE, TE, AE>>(
        &self,
        reducer: &R,
        preserved: &PreservedSet,
    ) -> ModelReduction<PL, TL, PE, TE, AE> {
        reducer.reduce_model(self, preserved)
    }
}

/// Profile-aware structural reducer operating on full [`UniversalModel`] instances.
pub trait ModelReducer<PL = String, TL = String, PE = (), TE = (), AE = ()> {
    /// Profile flags that this reducer handles soundly.
    fn supported_profiles(&self) -> UnipnProfile;

    /// Reduce `model` while keeping every node in `preserved` intact.
    fn reduce_model(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        preserved: &PreservedSet,
    ) -> ModelReduction<PL, TL, PE, TE, AE>;
}

/// One composable profile-aware structural reduction rule.
pub trait ReductionRule<PL = String, TL = String, PE = (), TE = (), AE = ()> {
    /// Human-readable rule identifier.
    fn name(&self) -> &'static str;

    /// Profile flags under which this rule is sound.
    fn supported_profiles(&self) -> UnipnProfile;

    /// Apply one step of this rule, returning `None` if no reduction applies.
    fn apply(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        preserved: &PreservedSet,
    ) -> Option<ModelReduction<PL, TL, PE, TE, AE>>;
}

fn identity_model_reduction<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone>(
    model: &UniversalModel<PL, TL, PE, TE, AE>,
) -> ModelReduction<PL, TL, PE, TE, AE> {
    let place_map = (0..model.net.num_places())
        .map(|i| Some(PlaceId(i)))
        .collect();
    let transition_map = (0..model.net.num_transitions())
        .map(|i| Some(TransitionId(i)))
        .collect();
    ModelReduction {
        model: model.clone(),
        place_map,
        transition_map,
        removed_places: 0,
        removed_transitions: 0,
    }
}

fn compose_opt_place_map(
    prev: &[Option<PlaceId>],
    step: &[Option<PlaceId>],
) -> Vec<Option<PlaceId>> {
    prev.iter()
        .map(|opt| opt.and_then(|p| step.get(p.index()).copied().flatten()))
        .collect()
}

fn compose_opt_trans_map(
    prev: &[Option<TransitionId>],
    step: &[Option<TransitionId>],
) -> Vec<Option<TransitionId>> {
    prev.iter()
        .map(|opt| opt.and_then(|t| step.get(t.index()).copied().flatten()))
        .collect()
}

fn profile_covered_by(active: UnipnProfile, supported: UnipnProfile) -> bool {
    active.flags().iter().all(|&f| supported.contains(f))
}

/// Composable fixed-point pipeline executing profile-checked [`ReductionRule`]s.
pub struct ReductionPipeline<PL = String, TL = String, PE = (), TE = (), AE = ()> {
    rules: Vec<Box<dyn ReductionRule<PL, TL, PE, TE, AE>>>,
    max_rounds: usize,
}

impl<PL, TL, PE, TE, AE> Default for ReductionPipeline<PL, TL, PE, TE, AE> {
    fn default() -> Self {
        Self::new()
    }
}

impl<PL, TL, PE, TE, AE> ReductionPipeline<PL, TL, PE, TE, AE> {
    /// Create an empty pipeline with a default cap of 8 fixed-point rounds.
    pub fn new() -> Self {
        Self {
            rules: Vec::new(),
            max_rounds: 8,
        }
    }

    /// Override the maximum number of fixed-point rounds.
    pub fn with_max_rounds(mut self, max_rounds: usize) -> Self {
        self.max_rounds = max_rounds;
        self
    }

    /// Register a [`ReductionRule`] in execution order.
    pub fn add_rule(&mut self, rule: Box<dyn ReductionRule<PL, TL, PE, TE, AE>>) {
        self.rules.push(rule);
    }
}

impl<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone> ModelReducer<PL, TL, PE, TE, AE>
    for ReductionPipeline<PL, TL, PE, TE, AE>
{
    fn supported_profiles(&self) -> UnipnProfile {
        let mut iter = self.rules.iter().map(|r| r.supported_profiles());
        let Some(first) = iter.next() else {
            return UnipnProfile::default();
        };
        iter.fold(first, |acc, p| {
            ProfileFlag::ALL
                .iter()
                .copied()
                .filter(|&f| acc.contains(f) && p.contains(f))
                .fold(UnipnProfile::default(), |u, f| u | f)
        })
    }

    fn reduce_model(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        preserved: &PreservedSet,
    ) -> ModelReduction<PL, TL, PE, TE, AE> {
        let orig_p = model.net.num_places();
        let orig_t = model.net.num_transitions();
        let mut cur = model.clone();
        let mut cur_preserved = preserved.clone();
        let mut acc_pmap: Vec<Option<PlaceId>> = (0..orig_p).map(|i| Some(PlaceId(i))).collect();
        let mut acc_tmap: Vec<Option<TransitionId>> =
            (0..orig_t).map(|i| Some(TransitionId(i))).collect();

        for _ in 0..self.max_rounds {
            let mut changed = false;
            for rule in &self.rules {
                if !profile_covered_by(cur.profiles, rule.supported_profiles()) {
                    continue;
                }
                if let Some(step) = rule.apply(&cur, &cur_preserved) {
                    let mut next_preserved = PreservedSet::new();
                    for &p in &cur_preserved.places {
                        if let Some(Some(np)) = step.place_map.get(p.index()) {
                            next_preserved.preserve_place(*np);
                        }
                    }
                    for &t in &cur_preserved.transitions {
                        if let Some(Some(nt)) = step.transition_map.get(t.index()) {
                            next_preserved.preserve_transition(*nt);
                        }
                    }
                    acc_pmap = compose_opt_place_map(&acc_pmap, &step.place_map);
                    acc_tmap = compose_opt_trans_map(&acc_tmap, &step.transition_map);
                    cur = step.model;
                    cur_preserved = next_preserved;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let removed_places = orig_p.saturating_sub(cur.net.num_places());
        let removed_transitions = orig_t.saturating_sub(cur.net.num_transitions());
        if removed_places == 0 && removed_transitions == 0 {
            return identity_model_reduction(model);
        }
        ModelReduction {
            model: cur,
            place_map: acc_pmap,
            transition_map: acc_tmap,
            removed_places,
            removed_transitions,
        }
    }
}

/// Sound built-in rule eliminating duplicate unprotected silent transitions
/// sharing the exact same `(Input, Output, Read, Inhibitor)` arc multiset.
///
/// Only runs on `LPN | ExtendedArcs` models (skips `Time`, `ArcTime`,
/// `Stochastic`, `Color`, `Data`, `Priority`, and `Parametric`).
#[derive(Clone, Copy, Debug, Default)]
pub struct DuplicateSilentTransitionRule;

impl<PL, TL, PE, TE, AE> ReductionRule<PL, TL, PE, TE, AE> for DuplicateSilentTransitionRule
where
    PL: Clone + NodeLabel,
    TL: Clone + NodeLabel,
    PE: Clone,
    TE: Clone,
    AE: Clone,
{
    fn name(&self) -> &'static str {
        "duplicate_silent_transition"
    }

    fn supported_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN | ProfileFlag::ExtendedArcs
    }

    fn apply(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        preserved: &PreservedSet,
    ) -> Option<ModelReduction<PL, TL, PE, TE, AE>> {
        if !profile_covered_by(
            model.profiles,
            <Self as ReductionRule<PL, TL, PE, TE, AE>>::supported_profiles(self),
        ) {
            return None;
        }
        let mut seen: std::collections::BTreeSet<Vec<(usize, u8, usize)>> =
            std::collections::BTreeSet::new();
        let mut drop_trans = vec![false; model.net.num_transitions()];
        let mut dropped_any = false;

        for t in &model.net.transitions {
            if preserved.is_transition_preserved(t.id)
                || !t.label.is_silent()
                || t.has_data()
                || t.timing.is_some()
                || t.priority != 0
            {
                continue;
            }
            let mut sig = Vec::new();
            let mut linear_ok = true;
            for arc in model.net.arcs_for(t.id) {
                if arc.inscription.is_some() || arc.timing.is_some() {
                    linear_ok = false;
                    break;
                }
                let dir_tag = match arc.direction {
                    ArcDir::Input => 0u8,
                    ArcDir::Output => 1u8,
                    ArcDir::Read => 2u8,
                    ArcDir::Inhibitor => 3u8,
                    ArcDir::Reset | ArcDir::Broadcast { .. } => {
                        linear_ok = false;
                        break;
                    }
                };
                sig.push((arc.place.index(), dir_tag, arc.weight));
            }
            if !linear_ok {
                continue;
            }
            sig.sort_unstable();
            if !seen.insert(sig) {
                drop_trans[t.id.index()] = true;
                dropped_any = true;
            }
        }

        if !dropped_any {
            return None;
        }

        let place_map: Vec<Option<PlaceId>> = (0..model.net.num_places())
            .map(|i| Some(PlaceId(i)))
            .collect();
        let mut transition_map = vec![None; model.net.num_transitions()];
        let mut new_transitions = Vec::new();
        for t in &model.net.transitions {
            if drop_trans[t.id.index()] {
                continue;
            }
            let new_id = TransitionId(new_transitions.len());
            transition_map[t.id.index()] = Some(new_id);
            let mut nt = t.clone();
            nt.id = new_id;
            new_transitions.push(nt);
        }
        let new_arcs: Vec<_> = model
            .net
            .arcs()
            .iter()
            .filter_map(|arc| {
                let new_t = transition_map[arc.transition.index()]?;
                let mut na = arc.clone();
                na.transition = new_t;
                Some(na)
            })
            .collect();
        let removed_transitions = model.net.num_transitions() - new_transitions.len();
        let new_net = Net::from_parts(model.net.places.clone(), new_transitions, new_arcs);
        let new_model = UniversalModel {
            net: new_net,
            initial: model.initial.clone(),
            profiles: model.profiles,
            data_store: model.data_store.clone(),
            param_spec: model.param_spec.clone(),
            degradations: model.degradations.clone(),
        };
        Some(ModelReduction {
            model: new_model,
            place_map,
            transition_map,
            removed_places: 0,
            removed_transitions,
        })
    }
}

impl<S: NetSchema> Net<S> {
    /// Apply any [`NetReducer<S>`] directly to this net and its initial marking.
    pub fn reduce_with<R: NetReducer<S>>(
        &self,
        initial: &Marking<S::Token>,
        reducer: &R,
        preserved: &PreservedSet,
    ) -> ReductionOutput<S> {
        reducer.reduce(self, initial, preserved)
    }
}

/// One composable schema-generic structural reduction rule over [`Net<S>`].
pub trait NetReductionRule<S: NetSchema> {
    /// Human-readable rule identifier.
    fn name(&self) -> &'static str;

    /// Apply one reduction step, returning `None` if no rewrite applies.
    fn apply_net(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        preserved: &PreservedSet,
    ) -> Option<ReductionOutput<S>>;
}

fn identity_net_reduction<S: NetSchema>(
    net: &Net<S>,
    initial: &Marking<S::Token>,
) -> ReductionOutput<S>
where
    Net<S>: Clone,
    S::Token: Clone,
{
    let place_map = (0..net.num_places()).map(|i| Some(PlaceId(i))).collect();
    let transition_map = (0..net.num_transitions())
        .map(|i| Some(TransitionId(i)))
        .collect();
    ReductionOutput {
        net: net.clone(),
        initial: initial.clone(),
        place_map,
        transition_map,
        removed_places: 0,
        removed_transitions: 0,
    }
}

/// Composable fixed-point pipeline executing [`NetReductionRule<S>`] rules
/// directly over any [`Net<S>`].
pub struct NetReductionPipeline<S: NetSchema> {
    rules: Vec<Box<dyn NetReductionRule<S>>>,
    max_rounds: usize,
}

impl<S: NetSchema> Default for NetReductionPipeline<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: NetSchema> NetReductionPipeline<S> {
    /// Create an empty pipeline with a default cap of 8 fixed-point rounds.
    pub fn new() -> Self {
        Self {
            rules: Vec::new(),
            max_rounds: 8,
        }
    }

    /// Override the maximum number of fixed-point rounds.
    pub fn with_max_rounds(mut self, max_rounds: usize) -> Self {
        self.max_rounds = max_rounds;
        self
    }

    /// Register a [`NetReductionRule`] in execution order.
    pub fn add_rule(&mut self, rule: Box<dyn NetReductionRule<S>>) {
        self.rules.push(rule);
    }
}

impl<S: NetSchema> NetReducer<S> for NetReductionPipeline<S>
where
    Net<S>: Clone,
    S::Token: Clone,
{
    fn reduce(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        preserved: &PreservedSet,
    ) -> ReductionOutput<S> {
        let orig_p = net.num_places();
        let orig_t = net.num_transitions();
        let mut cur_net = net.clone();
        let mut cur_init = initial.clone();
        let mut cur_preserved = preserved.clone();
        let mut acc_pmap: Vec<Option<PlaceId>> = (0..orig_p).map(|i| Some(PlaceId(i))).collect();
        let mut acc_tmap: Vec<Option<TransitionId>> =
            (0..orig_t).map(|i| Some(TransitionId(i))).collect();

        for _ in 0..self.max_rounds {
            let mut changed = false;
            for rule in &self.rules {
                if let Some(step) = rule.apply_net(&cur_net, &cur_init, &cur_preserved) {
                    let mut next_preserved = PreservedSet::new();
                    for &p in &cur_preserved.places {
                        if let Some(Some(np)) = step.place_map.get(p.index()) {
                            next_preserved.preserve_place(*np);
                        }
                    }
                    for &t in &cur_preserved.transitions {
                        if let Some(Some(nt)) = step.transition_map.get(t.index()) {
                            next_preserved.preserve_transition(*nt);
                        }
                    }
                    acc_pmap = compose_opt_place_map(&acc_pmap, &step.place_map);
                    acc_tmap = compose_opt_trans_map(&acc_tmap, &step.transition_map);
                    cur_net = step.net;
                    cur_init = step.initial;
                    cur_preserved = next_preserved;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let removed_places = orig_p.saturating_sub(cur_net.num_places());
        let removed_transitions = orig_t.saturating_sub(cur_net.num_transitions());
        if removed_places == 0 && removed_transitions == 0 {
            return identity_net_reduction(net, initial);
        }
        ReductionOutput {
            net: cur_net,
            initial: cur_init,
            place_map: acc_pmap,
            transition_map: acc_tmap,
            removed_places,
            removed_transitions,
        }
    }
}

/// Sound schema-generic rule eliminating duplicate unprotected silent transitions
/// sharing the exact same `(Input, Output, Read, Inhibitor)` arc multiset.
///
/// Only touches transitions whose priority, timing, guard, update, extension,
/// and incident arc annotations equal their respective `Default` values.
///
/// # Soundness Contract
///
/// Callers must ensure that `Default` values of non-`()` schema fields
/// represent absent/no-op semantics (no active guards or updates, no stochastic
/// rate competition, and no non-trivial timing or multi-server constraints).
/// This rule preserves discrete reachability, not stochastic firing rates. For
/// profile-gated [`UniversalModel`] reduction, prefer
/// [`DuplicateSilentTransitionRule`].
#[derive(Clone, Copy, Debug, Default)]
pub struct DuplicateSilentNetTransitionRule;

impl<S: NetSchema> NetReductionRule<S> for DuplicateSilentNetTransitionRule
where
    Place<S>: Clone,
    Transition<S>: Clone,
    Arc<S>: Clone,
    S::Token: Clone,
    S::TransitionLabel: NodeLabel,
    S::Priority: Default + PartialEq,
    S::Timing: Default + PartialEq,
    S::Guard: Default + PartialEq,
    S::Update: Default + PartialEq,
    S::TransitionExt: Default + PartialEq,
    S::ArcTiming: Default + PartialEq,
    S::ArcInscription: Default + PartialEq,
    S::ArcExt: Default + PartialEq,
{
    fn name(&self) -> &'static str {
        "duplicate_silent_net_transition"
    }

    fn apply_net(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        preserved: &PreservedSet,
    ) -> Option<ReductionOutput<S>> {
        let def_prio = S::Priority::default();
        let def_timing = S::Timing::default();
        let def_guard = S::Guard::default();
        let def_update = S::Update::default();
        let def_text = S::TransitionExt::default();
        let def_atiming = S::ArcTiming::default();
        let def_ainscr = S::ArcInscription::default();
        let def_aext = S::ArcExt::default();

        let mut seen: std::collections::BTreeSet<Vec<(usize, u8, usize)>> =
            std::collections::BTreeSet::new();
        let mut drop_trans = vec![false; net.num_transitions()];
        let mut dropped_any = false;

        for t in &net.transitions {
            if preserved.is_transition_preserved(t.id)
                || !t.label.is_silent()
                || t.priority != def_prio
                || t.timing != def_timing
                || t.guard != def_guard
                || t.update != def_update
                || t.ext != def_text
            {
                continue;
            }
            let mut sig = Vec::new();
            let mut linear_ok = true;
            for arc in net.arcs_for(t.id) {
                if arc.timing != def_atiming
                    || arc.inscription != def_ainscr
                    || arc.ext != def_aext
                {
                    linear_ok = false;
                    break;
                }
                let dir_tag = match arc.direction {
                    ArcDir::Input => 0u8,
                    ArcDir::Output => 1u8,
                    ArcDir::Read => 2u8,
                    ArcDir::Inhibitor => 3u8,
                    ArcDir::Reset | ArcDir::Broadcast { .. } => {
                        linear_ok = false;
                        break;
                    }
                };
                sig.push((arc.place.index(), dir_tag, arc.weight));
            }
            if !linear_ok {
                continue;
            }
            sig.sort_unstable();
            if !seen.insert(sig) {
                drop_trans[t.id.index()] = true;
                dropped_any = true;
            }
        }

        if !dropped_any {
            return None;
        }

        let place_map: Vec<Option<PlaceId>> = (0..net.num_places())
            .map(|i| Some(PlaceId(i)))
            .collect();
        let mut transition_map = vec![None; net.num_transitions()];
        let mut new_transitions = Vec::new();
        for t in &net.transitions {
            if drop_trans[t.id.index()] {
                continue;
            }
            let new_id = TransitionId(new_transitions.len());
            transition_map[t.id.index()] = Some(new_id);
            let mut nt = t.clone();
            nt.id = new_id;
            new_transitions.push(nt);
        }
        let new_arcs: Vec<_> = net
            .arcs()
            .iter()
            .filter_map(|arc| {
                let new_t = transition_map[arc.transition.index()]?;
                let mut na = arc.clone();
                na.transition = new_t;
                Some(na)
            })
            .collect();
        let removed_transitions = net.num_transitions() - new_transitions.len();
        let new_net = Net::from_parts(net.places.clone(), new_transitions, new_arcs);
        Some(ReductionOutput {
            net: new_net,
            initial: initial.clone(),
            place_map,
            transition_map,
            removed_places: 0,
            removed_transitions,
        })
    }
}
