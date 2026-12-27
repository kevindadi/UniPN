//! Romeo `.xml` Stopwatch Time Petri Net format codec.

use crate::net::ArcDir;
use super::super::interval::{Interval, UpperBound};

use super::super::codec::{CodecError, ExternalCodec, IdMap};
use super::super::gtspn::{ClockPolicy, TimingSpec};
use super::super::lpn::{UniversalBuilder, UniversalModel};
use super::super::profile::{DegradationReport, ProfileFlag, UnipnProfile};
use super::xml::{parse_xml, xml_escape};
use super::{FormatCaps, collect_export_degradations, parse_upper_bound};

const ROMEO_FORMAT: &str = "romeo";

/// Codec for Romeo `.xml` Stopwatch Time Petri Net models.
#[derive(Clone, Copy, Debug, Default)]
pub struct RomeoCodec;

impl ExternalCodec for RomeoCodec {
    fn format_id(&self) -> &'static str {
        ROMEO_FORMAT
    }

    fn native_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN | ProfileFlag::ExtendedArcs | ProfileFlag::Priority | ProfileFlag::Time
    }

    fn export(
        &self,
        model: &UniversalModel,
    ) -> Result<(String, IdMap, DegradationReport), CodecError> {
        let caps = FormatCaps {
            pass: "export_romeo",
            read_inhibitor: true,
            reset: true,
            broadcast: false,
            priority: true,
            transition_time: true,
            arc_time: false,
            stochastic: false,
            age_memory: true,
            resampling: false,
            core: false,
            urgent: false,
        };
        let (working, report) = collect_export_degradations(model, caps);
        let mut id_map = IdMap::new();
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<TPN>\n");

        for place in &working.net.places {
            let ext = (place.id.index() + 1).to_string();
            id_map.insert_place(place.id, &ext);
            let label = if place.kind.label.is_empty() {
                &place.name
            } else {
                &place.kind.label
            };
            let marking = working.initial.tokens(place.id);
            out.push_str(&format!(
                "  <place id=\"{ext}\" label=\"{}\" initialMarking=\"{marking}\"/>\n",
                xml_escape(label)
            ));
        }

        for transition in &working.net.transitions {
            let ext = (transition.id.index() + 1).to_string();
            id_map.insert_transition(transition.id, &ext);
            let label = if transition.kind.label.is_empty() {
                &transition.name
            } else {
                &transition.kind.label
            };
            let (interval, stopwatch) = match &transition.kind.timing {
                Some(ts) => {
                    if !ts.interval.is_valid() {
                        return Err(CodecError::InvalidModel {
                            detail: format!(
                                "transition '{}' has invalid firing interval",
                                transition.name
                            ),
                        });
                    }
                    (ts.interval, ts.policy == ClockPolicy::AgeMemory)
                }
                None => (Interval::unbounded(0), false),
            };
            let (lft, lft_open) = match interval.upper {
                UpperBound::Infinity => ("infinti".to_string(), true),
                UpperBound::Finite { value, open } => (value.to_string(), open),
            };
            out.push_str(&format!(
                "  <transition id=\"{ext}\" label=\"{}\" eft=\"{}\" lft=\"{lft}\" eft_open=\"{}\" lft_open=\"{lft_open}\" priority=\"{}\" stopwatch=\"{stopwatch}\"/>\n",
                xml_escape(label),
                interval.lower,
                interval.lower_open,
                transition.kind.priority
            ));
        }

        for arc in working.net.arcs() {
            if matches!(arc.direction, ArcDir::Broadcast { .. }) {
                continue;
            }
            let Some(p_ext) = id_map.place_ext(arc.place) else {
                return Err(CodecError::InvalidModel {
                    detail: format!("arc references unknown place {}", arc.place.index()),
                });
            };
            let Some(t_ext) = id_map.transition_ext(arc.transition) else {
                return Err(CodecError::InvalidModel {
                    detail: format!(
                        "arc references unknown transition {}",
                        arc.transition.index()
                    ),
                });
            };
            let kind = match arc.direction {
                ArcDir::Input => "PlaceTransition",
                ArcDir::Output => "TransitionPlace",
                ArcDir::Read => "read",
                ArcDir::Inhibitor => "logicalInhibitor",
                ArcDir::Reset => "reset",
                ArcDir::Broadcast { .. } => unreachable!(),
            };
            out.push_str(&format!(
                "  <arc place=\"{p_ext}\" transition=\"{t_ext}\" type=\"{kind}\" weight=\"{}\"/>\n",
                arc.weight
            ));
        }

        out.push_str("</TPN>\n");
        Ok((out, id_map, report))
    }

    fn import(&self, input: &str) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError> {
        let roots = parse_xml(input).map_err(|detail| CodecError::ParseError {
            format: ROMEO_FORMAT,
            detail,
        })?;
        let tpn = roots
            .iter()
            .find(|n| n.name == "TPN")
            .ok_or_else(|| CodecError::ParseError {
                format: ROMEO_FORMAT,
                detail: "missing <TPN> root element".to_string(),
            })?;

        let mut builder = UniversalBuilder::new();
        let mut id_map = IdMap::new();

        for place in tpn.children_named("place") {
            let ext = place.attr("id").ok_or_else(|| CodecError::ParseError {
                format: ROMEO_FORMAT,
                detail: "<place> missing 'id' attribute".to_string(),
            })?;
            if ext.is_empty() {
                return Err(CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: "<place> has empty 'id' attribute".to_string(),
                });
            }
            if id_map.place_id(ext).is_some() {
                return Err(CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("duplicate place id '{ext}'"),
                });
            }
            let label = place.attr("label").unwrap_or(ext);
            let marking = match place.attr("initialMarking") {
                Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("invalid initialMarking '{raw}' on place '{ext}'"),
                })?,
                None => 0,
            };
            let pid = builder.add_labeled_place(ext, label, marking);
            id_map.insert_place(pid, ext);
        }

        for transition in tpn.children_named("transition") {
            let ext = transition.attr("id").ok_or_else(|| CodecError::ParseError {
                format: ROMEO_FORMAT,
                detail: "<transition> missing 'id' attribute".to_string(),
            })?;
            if ext.is_empty() {
                return Err(CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: "<transition> has empty 'id' attribute".to_string(),
                });
            }
            if id_map.transition_id(ext).is_some() {
                return Err(CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("duplicate transition id '{ext}'"),
                });
            }
            let label = transition.attr("label").unwrap_or(ext);
            let eft = match transition.attr("eft") {
                Some(raw) => raw.parse::<u64>().map_err(|_| CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("invalid eft '{raw}' on transition '{ext}'"),
                })?,
                None => 0,
            };
            let eft_open = transition.attr("eft_open") == Some("true");
            let lft_open = transition.attr("lft_open") == Some("true");
            let upper = match transition.attr("lft") {
                Some(raw) => parse_upper_bound(raw, lft_open).map_err(|detail| {
                    CodecError::ParseError {
                        format: ROMEO_FORMAT,
                        detail,
                    }
                })?,
                None => UpperBound::Infinity,
            };
            let interval = Interval::new(eft, eft_open, upper).map_err(|e| {
                CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("invalid interval on transition '{ext}': {e:?}"),
                }
            })?;
            let priority = match transition.attr("priority") {
                Some(raw) => raw.parse::<i32>().map_err(|_| CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("invalid priority '{raw}' on transition '{ext}'"),
                })?,
                None => 0,
            };
            let policy = if transition.attr("stopwatch") == Some("true") {
                ClockPolicy::AgeMemory
            } else {
                ClockPolicy::EnablingMemory
            };
            let timing = TimingSpec::interval(interval).with_policy(policy);
            let tid = builder.add_timed_transition(ext, label, timing);
            builder.net_mut().transitions[tid.index()].kind.priority = priority;
            id_map.insert_transition(tid, ext);
        }

        for arc in tpn.children_named("arc") {
            let p_ext = arc.attr("place").ok_or_else(|| CodecError::ParseError {
                format: ROMEO_FORMAT,
                detail: "<arc> missing 'place' attribute".to_string(),
            })?;
            let t_ext = arc.attr("transition").ok_or_else(|| CodecError::ParseError {
                format: ROMEO_FORMAT,
                detail: "<arc> missing 'transition' attribute".to_string(),
            })?;
            let pid = id_map.place_id(p_ext).ok_or_else(|| CodecError::ParseError {
                format: ROMEO_FORMAT,
                detail: format!("arc references unknown place '{p_ext}'"),
            })?;
            let tid = id_map
                .transition_id(t_ext)
                .ok_or_else(|| CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("arc references unknown transition '{t_ext}'"),
                })?;
            let weight = match arc.attr("weight") {
                Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                    format: ROMEO_FORMAT,
                    detail: format!("invalid arc weight '{raw}'"),
                })?,
                None => 1,
            };
            match arc.attr("type").unwrap_or("PlaceTransition") {
                "PlaceTransition" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ROMEO_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_input(pid, tid, weight);
                }
                "TransitionPlace" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ROMEO_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_output(tid, pid, weight);
                }
                "read" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ROMEO_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_read(pid, tid, weight);
                }
                "logicalInhibitor" | "inhibitor" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ROMEO_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_inhibitor(pid, tid, weight);
                }
                "reset" => builder.add_reset(pid, tid),
                other => {
                    return Err(CodecError::ParseError {
                        format: ROMEO_FORMAT,
                        detail: format!("unsupported Romeo arc type '{other}'"),
                    });
                }
            }
        }

        Ok((builder.build_model(), id_map, DegradationReport::new()))
    }
}
