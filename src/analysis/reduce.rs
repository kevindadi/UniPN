//! Pluggable property-preserving structural Petri-net reduction traits.
//!
//! [`NetReducer`] abstracts structural net reductions (such as linear-sequence
//! agglomeration, redundant self-loop elimination, or domain-specific
//! property-preserving rewrites) behind a uniform contract accepting a
//! [`PreservedSet`] of observable places and transitions.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::net::{Marking, Net, PlaceId, TransitionId};
use crate::universal::{
    TokenInit, UniversalArc, UniversalModel, UniversalPlace, UniversalTransition,
};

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

/// Output of a [`NetReducer`] pass over a Petri net and initial marking.
#[derive(Clone, Debug, PartialEq)]
pub struct ReductionOutput<PK, TK, AK, T = usize> {
    pub net: Net<PK, TK, AK>,
    pub initial: Marking<T>,
    /// Index mapping from original place index to reduced [`PlaceId`] (`None` if eliminated).
    pub place_map: Vec<Option<PlaceId>>,
    /// Index mapping from original transition index to reduced [`TransitionId`] (`None` if eliminated).
    pub transition_map: Vec<Option<TransitionId>>,
    pub removed_places: usize,
    pub removed_transitions: usize,
}

/// Pluggable structural Petri-net reducer operating on any generic [`Net`].
pub trait NetReducer<PK, TK, AK, T = usize> {
    /// Reduce `net` and `initial` while preserving every element in `preserved`.
    fn reduce(
        &self,
        net: &Net<PK, TK, AK>,
        initial: &Marking<T>,
        preserved: &PreservedSet,
    ) -> ReductionOutput<PK, TK, AK, T>;
}

/// No-op [`NetReducer`] returning an unmodified clone with identity mappings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdentityReducer;

impl<PK: Clone, TK: Clone, AK: Clone, T: Clone> NetReducer<PK, TK, AK, T> for IdentityReducer {
    fn reduce(
        &self,
        net: &Net<PK, TK, AK>,
        initial: &Marking<T>,
        _preserved: &PreservedSet,
    ) -> ReductionOutput<PK, TK, AK, T> {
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

/// Result of applying a [`NetReducer`] to a [`UniversalModel`].
#[derive(Clone, Debug, PartialEq)]
pub struct ModelReduction<PL = String, TL = String> {
    pub model: UniversalModel<PL, TL>,
    pub place_map: Vec<Option<PlaceId>>,
    pub transition_map: Vec<Option<TransitionId>>,
    pub removed_places: usize,
    pub removed_transitions: usize,
}

impl<PL, TL> UniversalModel<PL, TL> {
    /// Apply any [`NetReducer`] to this model, remapping symbolic place
    /// capacities and returning the reduced [`UniversalModel`] plus node maps.
    pub fn reduce_with<R>(&self, reducer: &R, preserved: &PreservedSet) -> ModelReduction<PL, TL>
    where
        R: NetReducer<UniversalPlace<PL>, UniversalTransition<TL>, UniversalArc, TokenInit>,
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
}
