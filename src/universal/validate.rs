//! Structural and parameter validation for [`UniversalModel`].

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::net::{ArcDir, PlaceId, TransitionId};

use super::lpn::UniversalModel;

/// Structural or parameter invariant violation discovered in a [`UniversalModel`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValidationError {
    /// A place's stored `id` does not match its index in `net.places`.
    PlaceIdMismatch { index: usize, actual: PlaceId },
    /// A transition's stored `id` does not match its index in `net.transitions`.
    TransitionIdMismatch { index: usize, actual: TransitionId },
    /// The initial marking length does not equal `net.num_places()`.
    MarkingLengthMismatch { expected: usize, actual: usize },
    /// An arc references a place index outside `0..num_places`.
    UnknownArcPlace {
        arc_index: usize,
        place: PlaceId,
        num_places: usize,
    },
    /// An arc references a transition index outside `0..num_transitions`.
    UnknownArcTransition {
        arc_index: usize,
        transition: TransitionId,
        num_transitions: usize,
    },
    /// A broadcast arc targets a place index outside `0..num_places`.
    UnknownBroadcastTarget {
        arc_index: usize,
        target: PlaceId,
        num_places: usize,
    },
    /// Multiple broadcast arcs on the same transition share one source place.
    DuplicateBroadcastSource {
        arc_index: usize,
        transition: TransitionId,
        source: PlaceId,
    },
    /// A non-reset, non-broadcast arc has weight `0`.
    ZeroArcWeight { arc_index: usize },
    /// A place declares an invalid color sort (for example `lo > hi` or empty enum).
    InvalidPlaceColorSort { place: PlaceId },
    /// A transition carries an invalid timing interval or stochastic distribution.
    InvalidTransitionTiming {
        transition: TransitionId,
        detail: String,
    },
    /// An arc carries an empty dense-time age interval.
    InvalidArcTiming { arc_index: usize },
    /// A data store variable domain has inverted bounds (`lo > hi`).
    InvalidDataDomain { var: String, lo: i64, hi: i64 },
    /// A declared parameter has an invalid color sort.
    InvalidParamSort { param: String },
    /// `param_spec.symbolic_capacities` references a place index outside `0..num_places`.
    UnknownSymbolicCapacityPlace { place: PlaceId, num_places: usize },
    /// A transition carries an invalid concrete parametric interval.
    InvalidParamInterval { transition: TransitionId },
    /// An arc term carries a non-positive concrete multiplicity.
    InvalidArcMultiplicity { arc_index: usize },
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PlaceIdMismatch { index, actual } => {
                write!(f, "place at index {index} has mismatched id {}", actual.index())
            }
            Self::TransitionIdMismatch { index, actual } => {
                write!(
                    f,
                    "transition at index {index} has mismatched id {}",
                    actual.index()
                )
            }
            Self::MarkingLengthMismatch { expected, actual } => {
                write!(
                    f,
                    "initial marking length {actual} does not match place count {expected}"
                )
            }
            Self::UnknownArcPlace {
                arc_index,
                place,
                num_places,
            } => write!(
                f,
                "arc {arc_index} references unknown place {} (num_places={num_places})",
                place.index()
            ),
            Self::UnknownArcTransition {
                arc_index,
                transition,
                num_transitions,
            } => write!(
                f,
                "arc {arc_index} references unknown transition {} (num_transitions={num_transitions})",
                transition.index()
            ),
            Self::UnknownBroadcastTarget {
                arc_index,
                target,
                num_places,
            } => write!(
                f,
                "broadcast arc {arc_index} targets unknown place {} (num_places={num_places})",
                target.index()
            ),
            Self::DuplicateBroadcastSource {
                arc_index,
                transition,
                source,
            } => write!(
                f,
                "broadcast arc {arc_index} duplicates source place {} on transition {}",
                source.index(),
                transition.index()
            ),
            Self::ZeroArcWeight { arc_index } => {
                write!(f, "arc {arc_index} has invalid weight 0")
            }
            Self::InvalidPlaceColorSort { place } => {
                write!(f, "place {} has invalid color sort", place.index())
            }
            Self::InvalidTransitionTiming { transition, detail } => {
                write!(
                    f,
                    "transition {} has invalid timing spec: {detail}",
                    transition.index()
                )
            }
            Self::InvalidArcTiming { arc_index } => {
                write!(f, "arc {arc_index} has empty dense-time age interval")
            }
            Self::InvalidDataDomain { var, lo, hi } => {
                write!(f, "variable '{var}' has inverted domain [{lo}, {hi}]")
            }
            Self::InvalidParamSort { param } => {
                write!(f, "parameter '{param}' has invalid color sort")
            }
            Self::UnknownSymbolicCapacityPlace { place, num_places } => write!(
                f,
                "param_spec.symbolic_capacities references unknown place {} (num_places={num_places})",
                place.index()
            ),
            Self::InvalidParamInterval { transition } => {
                write!(
                    f,
                    "transition {} has invalid parametric interval",
                    transition.index()
                )
            }
            Self::InvalidArcMultiplicity { arc_index } => {
                write!(f, "arc {arc_index} has non-positive concrete multiplicity")
            }
        }
    }
}

impl std::error::Error for ValidationError {}

impl<PL, TL, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Collect all structural and parameter violations in deterministic order.
    ///
    /// Note that `initial.tokens(p) > capacity` is intentionally allowed because
    /// clamping and imported models may carry over-capacity initial markings.
    pub fn validate_all(&self) -> Vec<ValidationError> {
        let mut errors = Vec::new();
        let num_places = self.net.num_places();
        let num_transitions = self.net.num_transitions();

        for (index, place) in self.net.places.iter().enumerate() {
            if place.id.index() != index {
                errors.push(ValidationError::PlaceIdMismatch {
                    index,
                    actual: place.id,
                });
            }
            if let Some(sort) = &place.ext.color_sort
                && !sort.is_valid()
            {
                errors.push(ValidationError::InvalidPlaceColorSort { place: place.id });
            }
        }

        for (index, transition) in self.net.transitions.iter().enumerate() {
            if transition.id.index() != index {
                errors.push(ValidationError::TransitionIdMismatch {
                    index,
                    actual: transition.id,
                });
            }
            if let Some(timing) = &transition.timing {
                if let Err(err) = timing.validate() {
                    errors.push(ValidationError::InvalidTransitionTiming {
                        transition: transition.id,
                        detail: err.to_string(),
                    });
                }
                if let Some(pi) = &timing.param_interval
                    && !pi.has_params()
                    && pi.as_concrete().is_err()
                {
                    errors.push(ValidationError::InvalidParamInterval {
                        transition: transition.id,
                    });
                }
            }
        }

        if self.initial.len() != num_places {
            errors.push(ValidationError::MarkingLengthMismatch {
                expected: num_places,
                actual: self.initial.len(),
            });
        }

        let mut bcast_sources: BTreeSet<(TransitionId, PlaceId)> = BTreeSet::new();
        for (arc_index, arc) in self.net.arcs().iter().enumerate() {
            if arc.place.index() >= num_places {
                errors.push(ValidationError::UnknownArcPlace {
                    arc_index,
                    place: arc.place,
                    num_places,
                });
            }
            if arc.transition.index() >= num_transitions {
                errors.push(ValidationError::UnknownArcTransition {
                    arc_index,
                    transition: arc.transition,
                    num_transitions,
                });
            }
            match arc.direction {
                ArcDir::Broadcast { to } => {
                    if to.index() >= num_places {
                        errors.push(ValidationError::UnknownBroadcastTarget {
                            arc_index,
                            target: to,
                            num_places,
                        });
                    }
                    if !bcast_sources.insert((arc.transition, arc.place)) {
                        errors.push(ValidationError::DuplicateBroadcastSource {
                            arc_index,
                            transition: arc.transition,
                            source: arc.place,
                        });
                    }
                }
                ArcDir::Reset => {}
                ArcDir::Input | ArcDir::Output | ArcDir::Read | ArcDir::Inhibitor => {
                    if arc.weight == 0 {
                        errors.push(ValidationError::ZeroArcWeight { arc_index });
                    }
                }
            }
            if let Some(timing) = &arc.timing
                && let Some(interval) = timing.age_interval
                && !interval.is_valid()
            {
                errors.push(ValidationError::InvalidArcTiming { arc_index });
            }
            if let Some(data) = &arc.inscription {
                let bad_in = data.input_patterns.iter().any(|t| {
                    matches!(
                        t.multiplicity,
                        super::expr::Expr::Lit(super::expr::Val::Concrete(
                            super::expr::ConcreteVal::Int(n)
                        )) if n <= 0
                    )
                });
                let bad_out = data.output_terms.iter().any(|t| {
                    matches!(
                        t.multiplicity,
                        super::expr::Expr::Lit(super::expr::Val::Concrete(
                            super::expr::ConcreteVal::Int(n)
                        )) if n <= 0
                    )
                });
                if bad_in || bad_out {
                    errors.push(ValidationError::InvalidArcMultiplicity { arc_index });
                }
            }
        }

        for (var, &(lo, hi)) in &self.data_store.domains {
            if lo > hi {
                errors.push(ValidationError::InvalidDataDomain {
                    var: var.clone(),
                    lo,
                    hi,
                });
            }
        }

        for (param, decl) in &self.param_spec.params {
            if !decl.sort.is_valid() {
                errors.push(ValidationError::InvalidParamSort {
                    param: param.clone(),
                });
            }
        }

        for &place in self.param_spec.symbolic_capacities.keys() {
            if place.index() >= num_places {
                errors.push(ValidationError::UnknownSymbolicCapacityPlace { place, num_places });
            }
        }

        errors
    }

    /// Validate structural and parameter invariants, returning the first error.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let mut errors = self.validate_all();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.remove(0))
        }
    }
}
