//! Lossless lifts into [`UniversalModel`] and explicit forgetful projections.
//!
//! Lifts from plain P/T nets (`Net<(), (), ()>`), [`LabeledNet`], and [`PtNet`]
//! preserve structure, labels, roles, capacities, and arc directions with an
//! exact [`DegradationReport`]. Forgetful projections strip higher-profile
//! constraints explicitly and record each loss in the returned report.

use crate::labeled::{LabeledNet, Tag};
use crate::net::{Arc, ArcDir, Marking, Net, Place, PlaceClass, Transition};
use crate::pt::PtNet;

use super::lpn::{
    CapacityPolicy, PlaceRoleTag, TransitionRoleFlags, UniversalArc, UniversalModel, UniversalNet,
    UniversalPlace, UniversalTransition,
};
use super::profile::{ApproximationKind, DegradationReport, ProfileFlag};

const NON_LPN_FLAGS: &[(ProfileFlag, &str)] = &[
    (
        ProfileFlag::Time,
        "transition timing intervals dropped when forgetting to discrete LPN",
    ),
    (
        ProfileFlag::ArcTime,
        "arc age intervals dropped when forgetting to discrete LPN",
    ),
    (
        ProfileFlag::Stochastic,
        "stochastic firing delays and weights dropped when forgetting to discrete LPN",
    ),
    (
        ProfileFlag::Color,
        "colored token sorts and multiset expressions dropped when forgetting to discrete LPN",
    ),
    (
        ProfileFlag::Data,
        "data variables, guards, updates, and scopes dropped when forgetting to discrete LPN",
    ),
];

fn place_class_label(class: PlaceClass<()>) -> String {
    match class {
        PlaceClass::Resource(()) => "Resource".to_string(),
        PlaceClass::Control(sub) => format!("Control::{sub:?}"),
    }
}

fn lift_arcs<AK>(net: &Net<impl Sized, impl Sized, AK>) -> Vec<Arc<UniversalArc>> {
    net.arcs()
        .iter()
        .map(|arc| {
            Arc::new(
                arc.place,
                arc.transition,
                arc.direction,
                arc.weight,
                UniversalArc::default(),
            )
        })
        .collect()
}

impl From<&Net<(), (), ()>> for UniversalNet {
    fn from(net: &Net<(), (), ()>) -> Self {
        let places = net
            .places
            .iter()
            .map(|p| Place::new(p.id, p.name.clone(), UniversalPlace::default()))
            .collect();
        let transitions = net
            .transitions
            .iter()
            .map(|t| Transition::new(t.id, t.name.clone(), UniversalTransition::default()))
            .collect();
        let arcs = lift_arcs(net);
        Self::from_parts(places, transitions, arcs)
    }
}

impl<PL: ToString, TL: ToString> From<&LabeledNet<PL, TL>> for UniversalNet {
    fn from(net: &LabeledNet<PL, TL>) -> Self {
        let places = net
            .places
            .iter()
            .map(|p| {
                Place::new(
                    p.id,
                    p.name.clone(),
                    UniversalPlace::labeled(p.kind.0.to_string()),
                )
            })
            .collect();
        let transitions = net
            .transitions
            .iter()
            .map(|t| {
                Transition::new(
                    t.id,
                    t.name.clone(),
                    UniversalTransition::labeled(t.kind.0.to_string()),
                )
            })
            .collect();
        let arcs = lift_arcs(net);
        Self::from_parts(places, transitions, arcs)
    }
}

impl From<&PtNet> for UniversalNet {
    fn from(net: &PtNet) -> Self {
        let places = net
            .places
            .iter()
            .map(|p| {
                let kind = UniversalPlace::labeled(place_class_label(p.kind.place_type))
                    .with_role(PlaceRoleTag::from(p.kind.place_type))
                    .with_capacity(p.kind.capacity, CapacityPolicy::Clamp)
                    .with_span(p.kind.span.clone())
                    .with_saturate(false);
                Place::new(p.id, p.name.clone(), kind)
            })
            .collect();
        let transitions = net
            .transitions
            .iter()
            .map(|t| {
                let kind = UniversalTransition::labeled(format!("{:?}", t.kind.transition_type))
                    .with_role(TransitionRoleFlags::from_role(&t.kind));
                Transition::new(t.id, t.name.clone(), kind)
            })
            .collect();
        let arcs = lift_arcs(net);
        Self::from_parts(places, transitions, arcs)
    }
}

impl From<(&Net<(), (), ()>, Marking)> for UniversalModel {
    fn from((net, initial): (&Net<(), (), ()>, Marking)) -> Self {
        Self::from_plain_pt(net, initial)
    }
}

impl<PL: ToString, TL: ToString> From<(&LabeledNet<PL, TL>, Marking)> for UniversalModel {
    fn from((net, initial): (&LabeledNet<PL, TL>, Marking)) -> Self {
        Self::from_labeled(net, initial)
    }
}

impl From<(&PtNet, Marking)> for UniversalModel {
    fn from((net, initial): (&PtNet, Marking)) -> Self {
        Self::from_pt(net, initial)
    }
}

impl UniversalModel {
    /// Losslessly lift an unlabeled P/T net (`Net<(), (), ()>`) into a
    /// [`UniversalModel`].
    pub fn from_plain_pt(net: &Net<(), (), ()>, initial: Marking) -> Self {
        Self::new(UniversalNet::from(net), initial)
    }

    /// Losslessly lift a [`LabeledNet`] into a [`UniversalModel`], converting
    /// place and transition labels via `ToString`.
    pub fn from_labeled<PL: ToString, TL: ToString>(
        net: &LabeledNet<PL, TL>,
        initial: Marking,
    ) -> Self {
        let universal = UniversalNet::from(net);
        let mut profiles = Self::infer_profile(&universal);
        profiles.insert(ProfileFlag::Labeled);
        Self::with_profiles(universal, initial, profiles)
    }

    /// Losslessly lift a [`PtNet`] into a [`UniversalModel`], preserving place
    /// roles, spans, capacities with [`CapacityPolicy::Clamp`], transition
    /// labels, and [`TransitionRoleFlags`].
    pub fn from_pt(net: &PtNet, initial: Marking) -> Self {
        let universal = UniversalNet::from(net);
        let mut profiles = Self::infer_profile(&universal);
        profiles.insert(ProfileFlag::Labeled);
        Self::with_profiles(universal, initial, profiles)
    }

    /// Strip all non-LPN profile flags (`Time`, `ArcTime`, `Stochastic`,
    /// `Color`, `Data`), returning the relaxed model and the degradation
    /// entries introduced by this step.
    ///
    /// When [`UnipnProfile::is_lpn_subset`](super::profile::UnipnProfile::is_lpn_subset)
    /// is already true, this returns an identical clone and an empty (exact) report.
    pub fn forget_to_lpn(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        for &(flag, detail) in NON_LPN_FLAGS {
            if out.profiles.contains(flag) {
                out.profiles.remove(flag);
                step_report.record("forget_to_lpn", Some(flag), ApproximationKind::OverApprox, detail);
            }
        }

        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Drop static transition preemption priorities, returning the relaxed
    /// model and the degradation entries introduced by this step.
    pub fn forget_priorities(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        let has_nonzero_priority = out.net.transitions.iter().any(|t| t.kind.priority != 0);
        if out.profiles.contains(ProfileFlag::Priority) || has_nonzero_priority {
            for transition in &mut out.net.transitions {
                transition.kind.priority = 0;
            }
            out.profiles.remove(ProfileFlag::Priority);
            step_report.record(
                "forget_priorities",
                Some(ProfileFlag::Priority),
                ApproximationKind::OverApprox,
                "static transition preemption priorities zeroed; lower-priority firings are now admitted",
            );
        }

        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Project this model to an unbounded [`LabeledNet<String, String>`],
    /// returning the net, initial marking, and cumulative [`DegradationReport`].
    ///
    /// Higher-profile flags, priorities, rejecting capacities, clamping
    /// capacities, and broadcast arcs are reported explicitly rather than
    /// dropped silently.
    pub fn to_labeled_net(&self) -> (LabeledNet<String, String>, Marking, DegradationReport) {
        let mut report = self.degradations.clone();
        let (lpn_model, lpn_step) = self.forget_to_lpn();
        report.extend(lpn_step);
        let (plain_model, prio_step) = lpn_model.forget_priorities();
        report.extend(prio_step);

        let mut has_reject_cap = false;
        let mut has_clamp_cap = false;
        for place in &plain_model.net.places {
            if place.kind.capacity.is_some() {
                match place.kind.capacity_policy {
                    CapacityPolicy::Reject => has_reject_cap = true,
                    CapacityPolicy::Clamp => has_clamp_cap = true,
                }
            }
        }
        if has_reject_cap {
            report.record(
                "to_labeled_net",
                None,
                ApproximationKind::OverApprox,
                "rejecting place capacities relaxed because LabeledNet is unbounded",
            );
        }
        if has_clamp_cap {
            report.record(
                "to_labeled_net",
                None,
                ApproximationKind::Incomplete,
                "clamping place capacities cannot be represented faithfully in unbounded LabeledNet",
            );
        }

        let has_broadcast = plain_model
            .net
            .arcs()
            .iter()
            .any(|arc| matches!(arc.direction, ArcDir::Broadcast { .. }));
        if has_broadcast {
            report.record(
                "to_labeled_net",
                Some(ProfileFlag::ExtendedArcs),
                ApproximationKind::Incomplete,
                "broadcast arcs are not executed by LabeledNet firing semantics",
            );
        }

        let places = plain_model
            .net
            .places
            .iter()
            .map(|p| Place::new(p.id, p.name.clone(), Tag(p.kind.label.clone())))
            .collect();
        let transitions = plain_model
            .net
            .transitions
            .iter()
            .map(|t| Transition::new(t.id, t.name.clone(), Tag(t.kind.label.clone())))
            .collect();
        let arcs = plain_model
            .net
            .arcs()
            .iter()
            .map(|arc| Arc::new(arc.place, arc.transition, arc.direction, arc.weight, ()))
            .collect();

        (
            LabeledNet::from_parts(places, transitions, arcs),
            self.initial.clone(),
            report,
        )
    }
}
