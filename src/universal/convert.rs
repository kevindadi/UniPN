//! Lifts from bare [`Net<(), (), ()>`] and explicit forgetful projections over
//! [`UniversalModel`].
//!
//! Forgetful projections strip higher-profile features explicitly and record
//! every semantic loss in the returned [`DegradationReport`].

use crate::net::{Arc, ArcDir, Marking, Net, Place, Transition};

use super::gtspn::{ClockPolicy, Distribution};
use super::hlpn::ArcDataSpec;
use super::lpn::{
    CapacityPolicy, UniversalArc, UniversalModel, UniversalNet, UniversalPlace,
    UniversalTransition,
};
use super::param::{ParamSpec, TokenInit};
use super::profile::{ApproximationKind, DegradationReport, ProfileFlag};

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

impl From<(&Net<(), (), ()>, Marking)> for UniversalModel {
    fn from((net, initial): (&Net<(), (), ()>, Marking)) -> Self {
        Self::new(UniversalNet::from(net), initial)
    }
}

impl<PL: Clone, TL: Clone> UniversalModel<PL, TL> {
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
                match dist.support_enclosure() {
                    Ok((enclosure, _)) => {
                        if !timing.interval.is_valid() || !timing.interval.encloses(enclosure) {
                            has_invalid = true;
                        }
                    }
                    Err(_) => {
                        has_invalid = true;
                    }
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
                    "stochastic firing distribution dropped with invalid or non-enclosing timing interval",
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
        let needs_arc_rewrite = out.net.arcs().iter().any(|arc| {
            arc.kind
                .data
                .as_ref()
                .is_some_and(|d| d.has_data() || d.is_empty())
        });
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

    /// Strip uninstantiated symbolic parameters, replacing symbolic initial
    /// markings with `Count(0)` and clearing `param_spec` / `param_interval`.
    /// Records [`ApproximationKind::Incomplete`] whenever parametric content is dropped.
    pub fn forget_parametric(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        let mut had_params = out.profiles.contains(ProfileFlag::Parametric)
            || !out.param_spec.is_empty();
        out.param_spec = ParamSpec::new();

        for slot in &mut out.initial.0 {
            if matches!(slot, TokenInit::Symbolic(_)) {
                had_params = true;
                *slot = TokenInit::Count(0);
            }
        }
        for transition in &mut out.net.transitions {
            if let Some(timing) = &mut transition.kind.timing
                && timing.param_interval.take().is_some()
            {
                had_params = true;
            }
            if let Some(data) = &mut transition.kind.data
                && data.has_params()
            {
                had_params = true;
                if data.guard.as_ref().is_some_and(super::expr::BoolExpr::has_params) {
                    data.guard = None;
                }
                if let Some(upd) = &mut data.update {
                    upd.retain(|_, expr| !expr.has_params());
                    if upd.is_empty() {
                        data.update = None;
                    }
                }
                if data.is_empty() {
                    transition.kind.data = None;
                }
            }
        }
        let has_arc_params = out
            .net
            .arcs()
            .iter()
            .any(|a| a.kind.data.as_ref().is_some_and(ArcDataSpec::has_params));
        if has_arc_params {
            had_params = true;
            let (places, transitions, mut arcs) = out.net.into_parts();
            for arc in &mut arcs {
                if let Some(data) = &mut arc.kind.data
                    && data.has_params()
                {
                    if data.guard.as_ref().is_some_and(super::expr::BoolExpr::has_params) {
                        data.guard = None;
                    }
                    if let Some(upd) = &mut data.update {
                        upd.retain(|_, expr| !expr.has_params());
                        if upd.is_empty() {
                            data.update = None;
                        }
                    }
                    data.input_patterns.retain(|t| !t.has_params());
                    data.output_terms.retain(|t| !t.has_params());
                    if data.is_empty() {
                        arc.kind.data = None;
                    }
                }
            }
            out.net = UniversalNet::from_parts(places, transitions, arcs);
        }

        if had_params {
            out.profiles.remove(ProfileFlag::Parametric);
            step_report.record(
                "forget_parametric",
                Some(ProfileFlag::Parametric),
                ApproximationKind::Incomplete,
                "uninstantiated symbolic parameters dropped before concrete projection",
            );
        }

        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Strip token color sorts, colored arc expressions, structured colored
    /// input/output terms, and colored initial token bags while preserving
    /// discrete counts, data guards, updates, and variable bindings.
    pub fn forget_color(&self) -> (Self, DegradationReport) {
        let mut out = self.clone();
        let mut step_report = DegradationReport::new();

        let mut had_color = false;
        for slot in &mut out.initial.0 {
            if let TokenInit::Bag(bag) = slot {
                if bag.distinct_values().any(|v| *v != super::expr::DataVal::Unit) {
                    had_color = true;
                }
                *slot = TokenInit::Count(bag.total_count());
            }
        }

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
        let needs_arc_rewrite = out.net.arcs().iter().any(|arc| {
            arc.kind.data.as_ref().is_some_and(|d| {
                d.has_color()
                    || !d.input_patterns.is_empty()
                    || !d.output_terms.is_empty()
                    || d.is_empty()
            })
        });
        if has_arc_color {
            had_color = true;
        }
        let mut multiplicity_loss = false;
        if needs_arc_rewrite {
            let (places, transitions, mut arcs) = out.net.into_parts();
            for arc in &mut arcs {
                if let Some(spec) = &mut arc.kind.data {
                    if spec.arc_expr.is_some()
                        && spec.input_patterns.is_empty()
                        && spec.output_terms.is_empty()
                    {
                        multiplicity_loss = true;
                    }
                    if matches!(arc.direction, ArcDir::Input | ArcDir::Read)
                        && !spec.input_patterns.is_empty()
                    {
                        let mut sum = 0usize;
                        let mut ok = true;
                        for term in &spec.input_patterns {
                            match term.multiplicity {
                                super::expr::Expr::Lit(super::expr::Val::Concrete(
                                    super::expr::ConcreteVal::Int(n),
                                )) if n > 0 => {
                                    if let Ok(w) = usize::try_from(n) {
                                        sum = sum.saturating_add(w);
                                    } else {
                                        ok = false;
                                    }
                                }
                                _ => ok = false,
                            }
                        }
                        if ok && sum > 0 {
                            arc.weight = sum;
                        } else {
                            multiplicity_loss = true;
                        }
                    }
                    if arc.direction == ArcDir::Output && !spec.output_terms.is_empty() {
                        let mut sum = 0usize;
                        let mut ok = true;
                        for term in &spec.output_terms {
                            match term.multiplicity {
                                super::expr::Expr::Lit(super::expr::Val::Concrete(
                                    super::expr::ConcreteVal::Int(n),
                                )) if n > 0 => {
                                    if let Ok(w) = usize::try_from(n) {
                                        sum = sum.saturating_add(w);
                                    } else {
                                        ok = false;
                                    }
                                }
                                _ => ok = false,
                            }
                        }
                        if ok && sum > 0 {
                            arc.weight = sum;
                        } else {
                            multiplicity_loss = true;
                        }
                    }
                    spec.arc_expr = None;
                    spec.input_patterns.clear();
                    spec.output_terms.clear();
                    if spec.is_empty() {
                        arc.kind.data = None;
                    }
                }
            }
            out.net = UniversalNet::from_parts(places, transitions, arcs);
        }

        if out.profiles.contains(ProfileFlag::Color) || had_color || multiplicity_loss {
            out.profiles.remove(ProfileFlag::Color);
            let (kind, detail) = if multiplicity_loss {
                (
                    ApproximationKind::Incomplete,
                    "colored arc expressions or dynamic/opaque multiplicities dropped without exact weight folding",
                )
            } else {
                (
                    ApproximationKind::OverApprox,
                    "colored token sorts, arc expressions, and colored token bags dropped",
                )
            };
            step_report.record("forget_color", Some(ProfileFlag::Color), kind, detail);
        }

        out.degradations = self.degradations.clone();
        out.degradations.extend(step_report.clone());
        (out, step_report)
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

    /// Strip all non-LPN profile flags and payloads (`Parametric`, `Stochastic`,
    /// `Time`, `ArcTime`, `Data`, `Color`), returning the relaxed model and the
    /// degradation entries introduced by this step.
    pub fn forget_to_lpn(&self) -> (Self, DegradationReport) {
        let (concrete, mut step_report) = self.forget_parametric();
        let (untimed, time_step) = concrete.forget_timing();
        step_report.extend(time_step);
        let (no_data, data_step) = untimed.forget_data();
        step_report.extend(data_step);
        let (mut out, color_step) = no_data.forget_color();
        step_report.extend(color_step);

        out.degradations = self.degradations.clone();
        out.degradations.extend(step_report.clone());
        (out, step_report)
    }

    /// Project this model to a clean dense-time [`UniversalModel`] skeleton
    /// suitable for [`crate::analysis::tpn::state_class_graph`], returning the
    /// relaxed model and the cumulative [`DegradationReport`].
    ///
    /// Uninstantiated parameters, stochastic densities, data/color payloads,
    /// priorities, arc age intervals, non-enabling clock policies, core bindings,
    /// urgency, place capacities, and broadcast arcs are reported explicitly
    /// rather than dropped silently.
    pub fn to_timed_skeleton(&self) -> (Self, DegradationReport) {
        let mut report = self.degradations.clone();
        let (concrete, param_step) = self.forget_parametric();
        report.extend(param_step);
        let (no_stoch, stoch_step) = concrete.forget_stochastic();
        report.extend(stoch_step);
        let (no_data, data_step) = no_stoch.forget_data();
        report.extend(data_step);
        let (no_color, color_step) = no_data.forget_color();
        report.extend(color_step);
        let (mut timed, prio_step) = no_color.forget_priorities();
        report.extend(prio_step);

        let has_arc_time = timed.profiles.contains(ProfileFlag::ArcTime)
            || timed.net.arcs().iter().any(|arc| {
                arc.kind
                    .timing
                    .as_ref()
                    .is_some_and(|at| at.age_interval.is_some())
            });
        if has_arc_time {
            timed.profiles.remove(ProfileFlag::ArcTime);
            report.record(
                "to_timed_skeleton",
                Some(ProfileFlag::ArcTime),
                ApproximationKind::OverApprox,
                "arc age intervals relaxed because dense-time SCG only models transition firing intervals",
            );
        }

        let has_non_enabling_policy = timed.net.transitions.iter().any(|t| {
            t.kind
                .timing
                .as_ref()
                .is_some_and(|ts| ts.policy != ClockPolicy::EnablingMemory)
        });
        if has_non_enabling_policy {
            report.record(
                "to_timed_skeleton",
                None,
                ApproximationKind::Incomplete,
                "AgeMemory/Resampling clock policy cannot be represented in Merlin-Farber SCG",
            );
        }

        let has_core = timed
            .net
            .transitions
            .iter()
            .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.core.is_some()));
        if has_core {
            report.record(
                "to_timed_skeleton",
                None,
                ApproximationKind::Incomplete,
                "core bindings cannot be represented in Merlin-Farber SCG",
            );
        }

        let has_urgent = timed
            .net
            .transitions
            .iter()
            .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.urgent));
        if has_urgent {
            report.record(
                "to_timed_skeleton",
                None,
                ApproximationKind::OverApprox,
                "transition urgency dropped when projecting to dense-time SCG",
            );
        }

        record_unbounded_and_broadcast_losses("to_timed_skeleton", &timed, &mut report);

        // Actually strip the features reported above so runtime SCG behavior
        // matches `DegradationReport`.
        for place in &mut timed.net.places {
            place.kind.capacity = None;
        }
        for tr in &mut timed.net.transitions {
            if let Some(ts) = &mut tr.kind.timing {
                ts.urgent = false;
            }
        }
        let (places, transitions, mut arcs) = timed.net.into_parts();
        arcs.retain(|arc| !matches!(arc.direction, ArcDir::Broadcast { .. }));
        for arc in &mut arcs {
            arc.kind.timing = None;
        }
        timed.net = UniversalNet::from_parts(places, transitions, arcs);
        timed.profiles.remove(ProfileFlag::ArcTime);
        if !timed
            .net
            .arcs()
            .iter()
            .any(|arc| matches!(arc.direction, ArcDir::Read | ArcDir::Inhibitor | ArcDir::Reset))
        {
            timed.profiles.remove(ProfileFlag::ExtendedArcs);
        }

        timed.degradations = report.clone();
        (timed, report)
    }
}

fn record_unbounded_and_broadcast_losses<PL, TL>(
    pass: &str,
    model: &UniversalModel<PL, TL>,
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
            "rejecting place capacities relaxed because dense-time SCG is unbounded",
        );
    }
    if has_clamp_cap {
        report.record(
            pass,
            None,
            ApproximationKind::Incomplete,
            "clamping place capacities cannot be represented faithfully in unbounded dense-time SCG",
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
            "broadcast arcs are not executed by dense-time SCG firing semantics",
        );
    }
}
