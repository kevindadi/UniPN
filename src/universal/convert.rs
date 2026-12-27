//! Lossless lifts into [`UniversalModel`] and explicit forgetful projections.
//!
//! Lifts from plain P/T nets (`Net<(), (), ()>`), [`LabeledNet`], [`PtNet`],
//! [`TpnNet`], [`TimedNet`], [`CvnNet`], and [`HlnNet`] preserve structure,
//! labels, roles, capacities, timing constraints, colors, data stores, and arc
//! directions with an exact [`DegradationReport`]. Forgetful projections
//! strip higher-profile constraints explicitly and record each loss in the
//! returned report.

use std::collections::{BTreeMap, BTreeSet};

use crate::cvn::{CvnArcKind, CvnNet, CvnState};
use crate::hln::{HlnArcKind, HlnNet, HlnResource, HlnState, HlnVal, RwState};
use crate::labeled::{LabeledNet, Tag};
use crate::net::{Arc, ArcDir, Marking, Net, Place, PlaceCapacity, PlaceClass, Transition};
use crate::pt::PtNet;
use crate::timed::{TimedNet, TimedState};
use crate::tpn::{Interval, TpnNet, TpnTransition};

use super::gtspn::{
    ClockPolicy, Distribution, DistributionError, TimingSpec, time_interval_to_interval,
};
use super::hlpn::{ArcDataSpec, ColorSort, DataStoreSpec, TransitionDataSpec};
use super::lpn::{
    CapacityPolicy, PlaceRoleTag, TransitionRoleFlags, UniversalArc, UniversalModel, UniversalNet,
    UniversalPlace, UniversalTransition,
};
use super::profile::{ApproximationKind, DegradationReport, ProfileFlag};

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

impl<PL: ToString, TL: ToString> From<&TpnNet<PL, TL>> for UniversalNet {
    fn from(net: &TpnNet<PL, TL>) -> Self {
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
                let kind = UniversalTransition::labeled(t.kind.label.to_string())
                    .with_timing(TimingSpec::interval(t.kind.interval));
                Transition::new(t.id, t.name.clone(), kind)
            })
            .collect();
        let arcs = lift_arcs(net);
        Self::from_parts(places, transitions, arcs)
    }
}

impl<PL: ToString, TL: ToString> From<(&TpnNet<PL, TL>, Marking)> for UniversalModel {
    fn from((net, initial): (&TpnNet<PL, TL>, Marking)) -> Self {
        Self::from_tpn(net, initial)
    }
}

impl TryFrom<&TimedNet> for UniversalNet {
    type Error = DistributionError;

    fn try_from(net: &TimedNet) -> Result<Self, Self::Error> {
        let places = net
            .places
            .iter()
            .map(|p| {
                let kind = UniversalPlace::new()
                    .with_capacity(p.kind.capacity, CapacityPolicy::Clamp)
                    .with_saturate(p.kind.saturate);
                Place::new(p.id, p.name.clone(), kind)
            })
            .collect();
        let mut transitions = Vec::with_capacity(net.transitions.len());
        for t in &net.transitions {
            let interval = time_interval_to_interval(t.kind.interval)?;
            let policy = if t.kind.suspendable {
                ClockPolicy::AgeMemory
            } else {
                ClockPolicy::EnablingMemory
            };
            let timing = TimingSpec::interval(interval)
                .with_core(Some(t.kind.core))
                .with_policy(policy);
            let kind = UniversalTransition::new()
                .with_priority(t.kind.priority)
                .with_timing(timing);
            transitions.push(Transition::new(t.id, t.name.clone(), kind));
        }
        let arcs = lift_arcs(net);
        Ok(Self::from_parts(places, transitions, arcs))
    }
}

impl TryFrom<(&TimedNet, TimedState)> for UniversalModel {
    type Error = DistributionError;

    fn try_from((net, initial): (&TimedNet, TimedState)) -> Result<Self, Self::Error> {
        Self::try_from_timed(net, initial)
    }
}

fn hln_var_name_map(net: &HlnNet) -> BTreeMap<usize, String> {
    let mut by_name: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for place in &net.places {
        if let PlaceClass::Resource(
            HlnResource::Var { id, name } | HlnResource::Atomic { id, name },
        ) = &place.kind
        {
            by_name.entry(name.clone()).or_default().insert(*id);
        }
    }
    let mut map = BTreeMap::new();
    for (name, ids) in by_name {
        if ids.len() > 1 {
            for id in ids {
                map.insert(id, format!("{name}#{id}"));
            }
        } else if let Some(id) = ids.into_iter().next() {
            map.insert(id, name);
        }
    }
    map
}

fn resolve_var_name(map: &BTreeMap<usize, String>, id: usize) -> String {
    if let Some(name) = map.get(&id) {
        return name.clone();
    }
    let candidate = format!("var_{id}");
    if map.values().any(|v| v == &candidate) {
        format!("var#{id}")
    } else {
        candidate
    }
}

impl From<&CvnNet> for UniversalNet {
    fn from(net: &CvnNet) -> Self {
        let places = net
            .places
            .iter()
            .map(|p| {
                let mut kind = UniversalPlace::labeled(format!("{:?}", p.kind))
                    .with_role(PlaceRoleTag::from(&p.kind))
                    .with_capacity(p.kind.capacity(), CapacityPolicy::Reject);
                if let PlaceClass::Resource(rt) = &p.kind {
                    kind.metadata
                        .insert("cvn.resource".to_string(), format!("{rt:?}"));
                }
                Place::new(p.id, p.name.clone(), kind)
            })
            .collect();
        let transitions = net
            .transitions
            .iter()
            .map(|t| {
                let mut kind = UniversalTransition::labeled(format!("{:?}", t.kind.kind))
                    .with_role(TransitionRoleFlags::from_role(&t.kind));
                if let Some(scope) = &t.kind.scope {
                    kind.metadata.insert("cvn.scope".to_string(), scope.clone());
                }
                if let Some(family) = &t.kind.family {
                    kind.metadata
                        .insert("cvn.family".to_string(), family.clone());
                }
                if !t.kind.anchors.is_empty() {
                    kind.metadata
                        .insert("cvn.anchors".to_string(), t.kind.anchors.join(","));
                }
                Transition::new(t.id, t.name.clone(), kind)
            })
            .collect();
        let arcs = net
            .arcs()
            .iter()
            .map(|arc| {
                let data = match &arc.kind {
                    CvnArcKind::Plain => None,
                    CvnArcKind::Guard(expr) => Some(ArcDataSpec::guard(expr.clone())),
                    CvnArcKind::Update(update) => Some(ArcDataSpec::update(update.clone())),
                    CvnArcKind::DropVars(vars) => Some(ArcDataSpec::drop_vars(vars.clone())),
                };
                let mut kind = UniversalArc::default();
                if let Some(spec) = data {
                    kind = kind.with_data(spec);
                }
                Arc::new(arc.place, arc.transition, arc.direction, arc.weight, kind)
            })
            .collect();
        Self::from_parts(places, transitions, arcs)
    }
}

impl From<(&CvnNet, CvnState)> for UniversalModel {
    fn from((net, initial): (&CvnNet, CvnState)) -> Self {
        Self::from_cvn(net, initial)
    }
}

impl From<&HlnNet> for UniversalNet {
    fn from(net: &HlnNet) -> Self {
        let var_names = hln_var_name_map(net);
        let places = net
            .places
            .iter()
            .map(|p| {
                let sort = match &p.kind {
                    PlaceClass::Control(_) => ColorSort::ThreadToken,
                    PlaceClass::Resource(
                        HlnResource::Var { .. }
                        | HlnResource::Atomic { .. }
                        | HlnResource::Channel { .. },
                    ) => ColorSort::Named("HlnVal".to_string()),
                    PlaceClass::Resource(
                        HlnResource::Mutex { .. }
                        | HlnResource::RwLock { .. }
                        | HlnResource::Semaphore { .. },
                    ) => ColorSort::Dot,
                };
                let kind = UniversalPlace::labeled(format!("{:?}", p.kind))
                    .with_role(PlaceRoleTag::from(&p.kind))
                    .with_capacity(p.kind.capacity(), CapacityPolicy::Reject)
                    .with_color_sort(sort);
                Place::new(p.id, p.name.clone(), kind)
            })
            .collect();
        let transitions = net
            .transitions
            .iter()
            .map(|t| {
                let mut kind = UniversalTransition::labeled(format!("{:?}", t.kind.kind))
                    .with_role(TransitionRoleFlags::from_role(&t.kind));
                if !t.kind.reads_vars.is_empty() || !t.kind.writes_vars.is_empty() {
                    kind = kind.with_data(TransitionDataSpec {
                        guard: None,
                        guard_expr: None,
                        update: None,
                        reads_vars: t
                            .kind
                            .reads_vars
                            .iter()
                            .map(|&id| resolve_var_name(&var_names, id))
                            .collect(),
                        writes_vars: t
                            .kind
                            .writes_vars
                            .iter()
                            .map(|&id| resolve_var_name(&var_names, id))
                            .collect(),
                    });
                }
                if let Some(scope) = &t.kind.scope {
                    kind.metadata.insert("hln.scope".to_string(), scope.clone());
                }
                if let Some(sid) = &t.kind.sid {
                    kind.metadata.insert("hln.sid".to_string(), sid.clone());
                }
                if let Some(milestone) = &t.kind.milestone {
                    kind.metadata
                        .insert("hln.milestone".to_string(), milestone.clone());
                }
                if let Some(family) = &t.kind.family {
                    kind.metadata
                        .insert("hln.family".to_string(), family.clone());
                }
                if let Some(res_name) = &t.kind.resource_name {
                    kind.metadata
                        .insert("hln.resource_name".to_string(), res_name.clone());
                }
                if let Some(func_id) = t.kind.func_id {
                    kind.metadata
                        .insert("hln.func_id".to_string(), func_id.to_string());
                }
                if let Some(sid_idx) = t.kind.sid_idx {
                    kind.metadata
                        .insert("hln.sid_idx".to_string(), sid_idx.to_string());
                }
                if let Some(resource_id) = t.kind.resource_id {
                    kind.metadata
                        .insert("hln.resource_id".to_string(), resource_id.to_string());
                }
                if let Some(condvar_id) = t.kind.condvar_id {
                    kind.metadata
                        .insert("hln.condvar_id".to_string(), condvar_id.to_string());
                }
                Transition::new(t.id, t.name.clone(), kind)
            })
            .collect();
        let arcs = net
            .arcs()
            .iter()
            .map(|arc| {
                let data = match &arc.kind {
                    HlnArcKind::Plain => None,
                    HlnArcKind::Guard(expr) => Some(ArcDataSpec::guard(expr.clone())),
                    HlnArcKind::Update(update) => Some(ArcDataSpec::update(update.clone())),
                    HlnArcKind::Havoc(vars) => Some(ArcDataSpec::havoc_vars(vars.clone())),
                };
                let mut kind = UniversalArc::default();
                if let Some(spec) = data {
                    kind = kind.with_data(spec);
                }
                Arc::new(arc.place, arc.transition, arc.direction, arc.weight, kind)
            })
            .collect();
        Self::from_parts(places, transitions, arcs)
    }
}

impl From<(&HlnNet, HlnState)> for UniversalModel {
    fn from((net, initial): (&HlnNet, HlnState)) -> Self {
        Self::from_hln(net, initial)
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

    /// Losslessly lift a [`TpnNet`] into a [`UniversalModel`], preserving
    /// labels, firing intervals, and extended arcs.
    pub fn from_tpn<PL: ToString, TL: ToString>(
        net: &TpnNet<PL, TL>,
        initial: Marking,
    ) -> Self {
        let universal = UniversalNet::from(net);
        let mut profiles = Self::infer_profile(&universal);
        profiles.insert(ProfileFlag::Labeled);
        profiles.insert(ProfileFlag::Time);
        Self::with_profiles(universal, initial, profiles)
    }

    /// Losslessly lift a discrete PTPN [`TimedNet`] into a [`UniversalModel`],
    /// preserving place capacities with [`CapacityPolicy::Clamp`], saturation
    /// flags, priorities, core bindings, and stopwatch (`AgeMemory`) policies.
    pub fn try_from_timed(net: &TimedNet, initial: TimedState) -> Result<Self, DistributionError> {
        let universal = UniversalNet::try_from(net)?;
        let mut profiles = Self::infer_profile(&universal);
        profiles.insert(ProfileFlag::Time);
        Ok(Self::with_profiles(universal, initial.marking, profiles))
    }

    /// Strip stochastic firing distributions while keeping timing intervals,
    /// returning the relaxed model and the degradation entries introduced by
    /// this step.
    ///
    /// If any dropped distribution or its enclosing timing interval is invalid,
    /// the recorded degradation is [`ApproximationKind::Incomplete`]. Non-zero
    /// priorities embedded in [`Distribution::Immediate`] are preserved on the
    /// transition when `transition.kind.priority` is still `0`.
    pub fn forget_stochastic(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        let mut had_distribution = false;
        let mut has_invalid = false;
        for transition in &mut out.net.transitions {
            if let Some(timing) = &mut transition.kind.timing
                && let Some(dist) = timing.distribution.take()
            {
                had_distribution = true;
                if dist.validate().is_err() || !timing.interval.is_valid() {
                    has_invalid = true;
                }
                if let Distribution::Immediate { priority, .. } = dist
                    && priority != 0
                    && transition.kind.priority == 0
                {
                    transition.kind.priority = priority;
                    out.profiles.insert(ProfileFlag::Priority);
                }
            }
        }
        if out.profiles.contains(ProfileFlag::Stochastic) || had_distribution {
            out.profiles.remove(ProfileFlag::Stochastic);
            let (kind, detail) = if has_invalid {
                (
                    ApproximationKind::Incomplete,
                    "invalid stochastic firing distribution or timing interval dropped while keeping timing intervals",
                )
            } else {
                (
                    ApproximationKind::OverApprox,
                    "stochastic firing distributions dropped while keeping timing intervals",
                )
            };
            step_report.record(
                "forget_stochastic",
                Some(ProfileFlag::Stochastic),
                kind,
                detail,
            );
        }

        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Strip stochastic distributions, transition timing annotations, and arc
    /// age intervals, returning the untimed model and the degradation entries
    /// introduced by this step.
    pub fn forget_timing(&self) -> (Self, DegradationReport) {
        let (mut out, mut step_report) = self.forget_stochastic();

        let mut had_transition_timing = false;
        for transition in &mut out.net.transitions {
            if transition.kind.timing.take().is_some() {
                had_transition_timing = true;
            }
        }
        if out.profiles.contains(ProfileFlag::Time) || had_transition_timing {
            out.profiles.remove(ProfileFlag::Time);
            step_report.record(
                "forget_timing",
                Some(ProfileFlag::Time),
                ApproximationKind::OverApprox,
                "transition timing annotations dropped when forgetting to untimed LPN",
            );
        }

        let had_arc_timing = out.net.arcs().iter().any(|arc| arc.kind.timing.is_some());
        let had_age_interval = out.net.arcs().iter().any(|arc| {
            arc.kind
                .timing
                .as_ref()
                .is_some_and(|at| at.age_interval.is_some())
        });
        if had_arc_timing {
            let (places, transitions, mut arcs) = out.net.into_parts();
            for arc in &mut arcs {
                arc.kind.timing = None;
            }
            out.net = UniversalNet::from_parts(places, transitions, arcs);
        }
        if out.profiles.contains(ProfileFlag::ArcTime) || had_age_interval {
            out.profiles.remove(ProfileFlag::ArcTime);
            step_report.record(
                "forget_timing",
                Some(ProfileFlag::ArcTime),
                ApproximationKind::OverApprox,
                "arc age intervals dropped when forgetting to untimed LPN",
            );
        }

        out.degradations = self.degradations.clone();
        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Losslessly lift a [`CvnNet`] and initial [`CvnState`] into a
    /// [`UniversalModel`], preserving roles, rejecting capacities, guards,
    /// updates, scope drops, variable store values, domains, and attribution
    /// metadata.
    pub fn from_cvn(net: &CvnNet, initial: CvnState) -> Self {
        let universal = UniversalNet::from(net);
        let init_vars = initial
            .extra
            .vars
            .into_iter()
            .map(|(k, v)| (k, HlnVal::from_cvn_val(&v)))
            .collect();
        let data_store = DataStoreSpec {
            init_vars,
            domains: initial.extra.domains,
            initial_tokens: BTreeMap::new(),
        };
        let mut profiles = Self::infer_profile_with_store(&universal, &data_store);
        profiles.insert(ProfileFlag::Labeled);
        Self {
            net: universal,
            initial: initial.marking,
            profiles,
            data_store,
            degradations: DegradationReport::new(),
        }
    }

    /// Losslessly lift an [`HlnNet`] and initial [`HlnState`] into a
    /// [`UniversalModel`], preserving color sorts, initial colored tokens,
    /// variable values, guards, updates, havoc sets, read/write metadata, and
    /// concurrency roles.
    pub fn from_hln(net: &HlnNet, initial: HlnState) -> Self {
        let var_names = hln_var_name_map(net);
        let universal = UniversalNet::from(net);
        let init_vars = initial
            .vars
            .into_iter()
            .map(|(id, val)| (resolve_var_name(&var_names, id), val))
            .collect();
        let data_store = DataStoreSpec {
            init_vars,
            domains: BTreeMap::new(),
            initial_tokens: initial.control_tokens,
        };
        let mut degradations = DegradationReport::new();
        let mut omitted = Vec::new();
        if initial.mutexes.values().any(Option::is_some) {
            omitted.push("owned mutexes");
        }
        if initial.rwlocks.values().any(|s| *s != RwState::Free) {
            omitted.push("non-free rwlocks");
        }
        if initial.semaphores.values().any(|&p| p < 0) {
            omitted.push("negative semaphore counts");
        }
        if initial.channels.values().any(|q| !q.is_empty()) {
            omitted.push("queued channel messages");
        }
        if !initial.scopes.is_empty() {
            omitted.push("active scopes");
        }
        if !initial.finished.is_empty() {
            omitted.push("finished thread set");
        }
        if !omitted.is_empty() {
            degradations.record(
                "from_hln",
                Some(ProfileFlag::Color),
                ApproximationKind::Incomplete,
                format!(
                    "non-initial HLN runtime state omitted when lifting to UniversalModel: {}",
                    omitted.join(", ")
                ),
            );
        }

        let mut profiles = Self::infer_profile_with_store(&universal, &data_store);
        profiles.insert(ProfileFlag::Labeled);
        Self {
            net: universal,
            initial: initial.marking,
            profiles,
            data_store,
            degradations,
        }
    }

    /// Strip data guards, updates, scope drops, havoc sets, variable read/write
    /// annotations, initial variable bindings, and domains while preserving
    /// color sorts, colored arc expressions, and initial colored tokens.
    pub fn forget_data(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        let mut had_data = out.data_store.has_data();
        out.data_store.init_vars.clear();
        out.data_store.domains.clear();

        for transition in &mut out.net.transitions {
            if let Some(data) = transition.kind.data.take()
                && !data.is_empty()
            {
                had_data = true;
            }
        }

        let has_arc_data = out
            .net
            .arcs()
            .iter()
            .any(|arc| arc.kind.data.as_ref().is_some_and(ArcDataSpec::has_data));
        let needs_arc_rewrite = out
            .net
            .arcs()
            .iter()
            .any(|arc| arc.kind.data.as_ref().is_some_and(|d| d.has_data() || d.is_empty()));
        if has_arc_data {
            had_data = true;
        }
        if needs_arc_rewrite {
            let (places, transitions, mut arcs) = out.net.into_parts();
            for arc in &mut arcs {
                if let Some(spec) = &mut arc.kind.data {
                    spec.guard = None;
                    spec.update = None;
                    spec.drop_vars.clear();
                    spec.havoc_vars.clear();
                    if spec.is_empty() {
                        arc.kind.data = None;
                    }
                }
            }
            out.net = UniversalNet::from_parts(places, transitions, arcs);
        }

        if out.profiles.contains(ProfileFlag::Data) || had_data {
            out.profiles.remove(ProfileFlag::Data);
            step_report.record(
                "forget_data",
                Some(ProfileFlag::Data),
                ApproximationKind::OverApprox,
                "data variables, guards, updates, scopes, and havoc sets dropped when relaxing data constraints",
            );
        }

        out.degradations = self.degradations.clone();
        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Strip token color sorts, colored arc expressions, and initial colored
    /// control tokens while preserving data guards, updates, and variable
    /// bindings.
    pub fn forget_color(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        let mut had_color = out.data_store.has_colored_tokens();
        out.data_store.initial_tokens.clear();

        for place in &mut out.net.places {
            if let Some(sort) = place.kind.color_sort.take()
                && sort.is_colored()
            {
                had_color = true;
            }
        }

        let has_arc_color = out
            .net
            .arcs()
            .iter()
            .any(|arc| arc.kind.data.as_ref().is_some_and(ArcDataSpec::has_color));
        let needs_arc_rewrite = out
            .net
            .arcs()
            .iter()
            .any(|arc| arc.kind.data.as_ref().is_some_and(|d| d.has_color() || d.is_empty()));
        if has_arc_color {
            had_color = true;
        }
        if needs_arc_rewrite {
            let (places, transitions, mut arcs) = out.net.into_parts();
            for arc in &mut arcs {
                if let Some(spec) = &mut arc.kind.data {
                    spec.arc_expr = None;
                    if spec.is_empty() {
                        arc.kind.data = None;
                    }
                }
            }
            out.net = UniversalNet::from_parts(places, transitions, arcs);
        }

        if out.profiles.contains(ProfileFlag::Color) || had_color {
            out.profiles.remove(ProfileFlag::Color);
            step_report.record(
                "forget_color",
                Some(ProfileFlag::Color),
                ApproximationKind::OverApprox,
                "colored token sorts, arc expressions, and initial colored tokens dropped",
            );
        }

        out.degradations = self.degradations.clone();
        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Strip all non-LPN profile flags and payloads (`Stochastic`, `Time`,
    /// `ArcTime`, `Data`, `Color`), returning the relaxed model and the
    /// degradation entries introduced by this step.
    ///
    /// When [`UnipnProfile::is_lpn_subset`](super::profile::UnipnProfile::is_lpn_subset)
    /// is already true and no timing/data/color payloads are attached, this
    /// returns an identical clone and an empty (exact) report.
    pub fn forget_to_lpn(&self) -> (Self, DegradationReport) {
        let (untimed, mut step_report) = self.forget_timing();
        let (no_data, data_step) = untimed.forget_data();
        step_report.extend(data_step);
        let (mut out, color_step) = no_data.forget_color();
        step_report.extend(color_step);

        out.degradations = self.degradations.clone();
        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Project this model to a dense-time [`TpnNet<String, String>`], returning
    /// the net, initial marking, and cumulative [`DegradationReport`].
    ///
    /// Stochastic densities, data/color payloads and flags, priorities, arc age
    /// intervals, non-enabling-memory clock policies, core bindings, urgency,
    /// place capacities, and broadcast arcs are reported explicitly rather than
    /// dropped silently.
    pub fn to_tpn_net(&self) -> (TpnNet<String, String>, Marking, DegradationReport) {
        let mut report = self.degradations.clone();
        let (no_stoch, stoch_step) = self.forget_stochastic();
        report.extend(stoch_step);
        let (no_data, data_step) = no_stoch.forget_data();
        report.extend(data_step);
        let (no_color, color_step) = no_data.forget_color();
        report.extend(color_step);
        let (plain_model, prio_step) = no_color.forget_priorities();
        report.extend(prio_step);

        let has_arc_time = plain_model.profiles.contains(ProfileFlag::ArcTime)
            || plain_model.net.arcs().iter().any(|arc| {
                arc.kind
                    .timing
                    .as_ref()
                    .is_some_and(|at| at.age_interval.is_some())
            });
        if has_arc_time {
            report.record(
                "to_tpn_net",
                Some(ProfileFlag::ArcTime),
                ApproximationKind::OverApprox,
                "arc age intervals relaxed because TpnNet only supports transition firing intervals",
            );
        }

        let has_non_enabling_policy = plain_model.net.transitions.iter().any(|t| {
            t.kind
                .timing
                .as_ref()
                .is_some_and(|ts| ts.policy != ClockPolicy::EnablingMemory)
        });
        if has_non_enabling_policy {
            report.record(
                "to_tpn_net",
                None,
                ApproximationKind::Incomplete,
                "AgeMemory/Resampling clock policy cannot be represented in Merlin-Farber TpnNet",
            );
        }

        let has_core = plain_model
            .net
            .transitions
            .iter()
            .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.core.is_some()));
        if has_core {
            report.record(
                "to_tpn_net",
                None,
                ApproximationKind::Incomplete,
                "PTPN core bindings cannot be represented in TpnNet",
            );
        }

        let has_urgent = plain_model
            .net
            .transitions
            .iter()
            .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.urgent));
        if has_urgent {
            report.record(
                "to_tpn_net",
                None,
                ApproximationKind::OverApprox,
                "transition urgency dropped when projecting to TpnNet",
            );
        }

        record_unbounded_and_broadcast_losses("to_tpn_net", &plain_model, &mut report);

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
            .map(|t| {
                let interval = t
                    .kind
                    .timing
                    .as_ref()
                    .map_or(Interval::unbounded(0), |ts| ts.interval);
                Transition::new(
                    t.id,
                    t.name.clone(),
                    TpnTransition::new(t.kind.label.clone(), interval),
                )
            })
            .collect();
        let arcs = plain_model
            .net
            .arcs()
            .iter()
            .map(|arc| Arc::new(arc.place, arc.transition, arc.direction, arc.weight, ()))
            .collect();

        (
            TpnNet::from_parts(places, transitions, arcs),
            self.initial.clone(),
            report,
        )
    }

    /// Drop static transition preemption priorities (including priorities
    /// embedded in [`Distribution::Immediate`]), returning the relaxed model
    /// and the degradation entries introduced by this step.
    pub fn forget_priorities(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        let has_nonzero_priority = out.net.transitions.iter().any(|t| {
            t.kind.priority != 0
                || t.kind.timing.as_ref().is_some_and(|ts| {
                    matches!(
                        ts.distribution,
                        Some(Distribution::Immediate { priority, .. }) if priority != 0
                    )
                })
        });
        if out.profiles.contains(ProfileFlag::Priority) || has_nonzero_priority {
            for transition in &mut out.net.transitions {
                transition.kind.priority = 0;
                if let Some(timing) = &mut transition.kind.timing
                    && let Some(Distribution::Immediate { priority, .. }) =
                        &mut timing.distribution
                {
                    *priority = 0;
                }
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

        record_unbounded_and_broadcast_losses("to_labeled_net", &plain_model, &mut report);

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

fn record_unbounded_and_broadcast_losses(
    pass: &str,
    model: &UniversalModel,
    report: &mut DegradationReport,
) {
    let mut has_reject_cap = false;
    let mut has_clamp_cap = false;
    for place in &model.net.places {
        if place.kind.capacity.is_some() {
            match place.kind.capacity_policy {
                CapacityPolicy::Reject => has_reject_cap = true,
                CapacityPolicy::Clamp => has_clamp_cap = true,
            }
        }
    }
    if has_reject_cap {
        report.record(
            pass,
            None,
            ApproximationKind::OverApprox,
            "rejecting place capacities relaxed because target net is unbounded",
        );
    }
    if has_clamp_cap {
        report.record(
            pass,
            None,
            ApproximationKind::Incomplete,
            "clamping place capacities cannot be represented faithfully in unbounded target net",
        );
    }

    let has_broadcast = model
        .net
        .arcs()
        .iter()
        .any(|arc| matches!(arc.direction, ArcDir::Broadcast { .. }));
    if has_broadcast {
        report.record(
            pass,
            Some(ProfileFlag::ExtendedArcs),
            ApproximationKind::Incomplete,
            "broadcast arcs are not executed by target net firing semantics",
        );
    }
}
