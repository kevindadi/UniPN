//! External Petri-net format codecs (PNML, Tina, LoLA, Romeo, TAPAAL, ORIS).

#[cfg(feature = "json")]
pub mod json;
pub mod lola;
pub mod oris;
pub mod pnml;
pub mod romeo;
pub mod tapaal;
pub mod tina;
pub mod xml;

#[cfg(feature = "json")]
pub use json::JsonCodec;
pub use lola::LolaCodec;
pub use oris::OrisCodec;
pub use pnml::PnmlCodec;
pub use romeo::RomeoCodec;
pub use tapaal::TapaalCodec;
pub use tina::TinaCodec;

use crate::net::ArcDir;
use super::interval::{Interval, UpperBound};

use super::gtspn::ClockPolicy;
use super::lpn::{CapacityPolicy, UniversalModel};
use super::profile::{ApproximationKind, DegradationReport, ProfileFlag};

/// Capability mask describing what a target external format preserves faithfully.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FormatCaps {
    pub pass: &'static str,
    pub read_inhibitor: bool,
    pub reset: bool,
    pub broadcast: bool,
    pub priority: bool,
    pub transition_time: bool,
    pub arc_time: bool,
    pub stochastic: bool,
    pub age_memory: bool,
    pub resampling: bool,
    pub core: bool,
    pub urgent: bool,
}

pub(crate) fn collect_export_degradations(
    model: &UniversalModel,
    caps: FormatCaps,
) -> (UniversalModel, DegradationReport) {
    let mut report = model.degradations.clone();
    let (working, param_step) = model.forget_parametric();
    report.extend(param_step);
    let mut working = working;

    if !caps.stochastic {
        let (next, step) = working.forget_stochastic();
        report.extend(step);
        working = next;
    }

    let (next, data_step) = working.forget_data();
    report.extend(data_step);
    working = next;

    let (next, color_step) = working.forget_color();
    report.extend(color_step);
    working = next;

    if !caps.priority {
        let (next, prio_step) = working.forget_priorities();
        report.extend(prio_step);
        working = next;
    }

    let has_read_or_inhib = working
        .net
        .arcs()
        .iter()
        .any(|a| matches!(a.direction, ArcDir::Read | ArcDir::Inhibitor));
    if !caps.read_inhibitor && has_read_or_inhib {
        report.record(
            caps.pass,
            Some(ProfileFlag::ExtendedArcs),
            ApproximationKind::Incomplete,
            "read/inhibitor arcs are not supported by target format",
        );
    }

    let has_reset = working
        .net
        .arcs()
        .iter()
        .any(|a| matches!(a.direction, ArcDir::Reset));
    if !caps.reset && has_reset {
        report.record(
            caps.pass,
            Some(ProfileFlag::ExtendedArcs),
            ApproximationKind::Incomplete,
            "reset arcs are not supported by target format",
        );
    }

    let has_broadcast = working
        .net
        .arcs()
        .iter()
        .any(|a| matches!(a.direction, ArcDir::Broadcast { .. }));
    if !caps.broadcast && has_broadcast {
        report.record(
            caps.pass,
            Some(ProfileFlag::ExtendedArcs),
            ApproximationKind::Incomplete,
            "broadcast arcs are not supported by target format",
        );
    }

    let has_reject_cap = working
        .net
        .places
        .iter()
        .any(|p| p.kind.capacity.is_some() && p.kind.capacity_policy == CapacityPolicy::Reject);
    if has_reject_cap {
        report.record(
            caps.pass,
            None,
            ApproximationKind::OverApprox,
            "rejecting place capacities relaxed because target format is unbounded",
        );
    }

    let has_clamp_cap = working
        .net
        .places
        .iter()
        .any(|p| p.kind.capacity.is_some() && p.kind.capacity_policy == CapacityPolicy::Clamp);
    if has_clamp_cap {
        report.record(
            caps.pass,
            None,
            ApproximationKind::Incomplete,
            "clamping place capacities cannot be represented faithfully in target format",
        );
    }

    let has_any_timing_spec = working.net.transitions.iter().any(|t| t.kind.timing.is_some());
    let has_non_trivial_timing = working
        .net
        .transitions
        .iter()
        .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.interval != Interval::unbounded(0)));
    if !caps.transition_time
        && (has_non_trivial_timing
            || (!has_any_timing_spec && working.profiles.contains(ProfileFlag::Time)))
    {
        report.record(
            caps.pass,
            Some(ProfileFlag::Time),
            ApproximationKind::OverApprox,
            "transition timing intervals dropped by target format",
        );
    }

    let dropped_time = (!caps.transition_time).then_some(ProfileFlag::Time);

    let has_arc_time = working.profiles.contains(ProfileFlag::ArcTime)
        || working
            .net
            .arcs()
            .iter()
            .any(|a| a.kind.timing.as_ref().is_some_and(|at| at.age_interval.is_some()));
    if !caps.arc_time && has_arc_time {
        report.record(
            caps.pass,
            Some(ProfileFlag::ArcTime),
            ApproximationKind::OverApprox,
            "arc age intervals dropped by target format",
        );
    }

    let has_age_memory = working.net.transitions.iter().any(|t| {
        t.kind
            .timing
            .as_ref()
            .is_some_and(|ts| ts.policy == ClockPolicy::AgeMemory)
    });
    if !caps.age_memory && has_age_memory {
        report.record(
            caps.pass,
            dropped_time,
            ApproximationKind::Incomplete,
            "AgeMemory/stopwatch clock policy is not supported by target format",
        );
    }

    let has_resampling = working.net.transitions.iter().any(|t| {
        t.kind
            .timing
            .as_ref()
            .is_some_and(|ts| ts.policy == ClockPolicy::Resampling)
    });
    if !caps.resampling && has_resampling {
        report.record(
            caps.pass,
            dropped_time,
            ApproximationKind::Incomplete,
            "Resampling clock policy is not supported by target format",
        );
    }

    let has_core = working
        .net
        .transitions
        .iter()
        .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.core.is_some()));
    if !caps.core && has_core {
        report.record(
            caps.pass,
            dropped_time,
            ApproximationKind::Incomplete,
            "PTPN core bindings are not supported by target format",
        );
    }

    let has_urgent = working
        .net
        .transitions
        .iter()
        .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.urgent));
    if !caps.urgent && has_urgent {
        report.record(
            caps.pass,
            dropped_time,
            ApproximationKind::OverApprox,
            "transition urgency flag dropped by target format",
        );
    }

    (working, report)
}

pub(crate) fn parse_upper_bound(raw: &str, open: bool) -> Result<UpperBound, String> {
    let lower = raw.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "inf" | "infinity" | "infinti" | "w" | "+inf") {
        Ok(UpperBound::Infinity)
    } else {
        let value = raw
            .trim()
            .parse::<u64>()
            .map_err(|_| format!("invalid interval upper bound '{raw}'"))?;
        Ok(UpperBound::Finite { value, open })
    }
}

pub(crate) fn format_interval_std(interval: Interval) -> String {
    let left = if interval.lower_open { '(' } else { '[' };
    match interval.upper {
        UpperBound::Infinity => format!("{left}{},inf)", interval.lower),
        UpperBound::Finite { value, open } => {
            let right = if open { ')' } else { ']' };
            format!("{left}{},{value}{right}", interval.lower)
        }
    }
}

pub(crate) fn parse_interval_std(raw: &str) -> Result<Interval, String> {
    let s = raw.trim();
    if s.len() < 5 {
        return Err(format!("invalid interval '{raw}'"));
    }
    let lower_open = match s.as_bytes()[0] {
        b'[' => false,
        b'(' | b']' => true,
        _ => return Err(format!("invalid interval opening delimiter in '{raw}'")),
    };
    let upper_open = match s.as_bytes()[s.len() - 1] {
        b']' => false,
        b')' | b'[' => true,
        _ => return Err(format!("invalid interval closing delimiter in '{raw}'")),
    };
    let inner = &s[1..s.len() - 1];
    let Some((lo_s, hi_s)) = inner.split_once(',') else {
        return Err(format!("interval '{raw}' missing comma separator"));
    };
    let lower = lo_s
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("invalid interval lower bound '{lo_s}'"))?;
    let upper = parse_upper_bound(hi_s, upper_open)?;
    Interval::new(lower, lower_open, upper).map_err(|e| format!("empty interval '{raw}': {e:?}"))
}
