//! TAPAAL `.tapn` Timed-Arc Petri Net XML format codec.

use std::collections::BTreeSet;

use crate::net::ArcDir;
use super::super::interval::Interval;

use super::super::codec::{CodecError, ExternalCodec, IdMap};
use super::super::gtspn::{ArcTiming, TimingSpec};
use super::super::lpn::{UniversalArc, UniversalBuilder, UniversalModel};
use super::super::profile::{DegradationReport, ProfileFlag, UnipnProfile};
use super::xml::{parse_xml, xml_escape};
use super::{FormatCaps, collect_export_degradations, format_interval_std, parse_interval_std};

const TAPAAL_FORMAT: &str = "tapaal";

/// Codec for TAPAAL `.tapn` Timed-Arc Petri Net XML files.
#[derive(Clone, Copy, Debug, Default)]
pub struct TapaalCodec;

impl ExternalCodec for TapaalCodec {
    fn format_id(&self) -> &'static str {
        TAPAAL_FORMAT
    }

    fn native_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN | ProfileFlag::ExtendedArcs | ProfileFlag::ArcTime
    }

    fn export(
        &self,
        model: &UniversalModel,
    ) -> Result<(String, IdMap, DegradationReport), CodecError> {
        let caps = FormatCaps {
            pass: "export_tapaal",
            read_inhibitor: true,
            reset: false,
            broadcast: false,
            priority: false,
            transition_time: false,
            arc_time: true,
            stochastic: false,
            age_memory: false,
            resampling: false,
            core: false,
            urgent: true,
        };
        let (working, report) = collect_export_degradations(model, caps);
        let mut id_map = IdMap::new();
        let mut used = BTreeSet::new();
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<pnml>\n");
        out.push_str("  <net id=\"unipn\" type=\"P/T net\">\n");

        for place in &working.net.places {
            let ext = IdMap::sanitize_id("p", &place.name, place.id.index(), &mut used);
            id_map.insert_place(place.id, &ext);
            let label = if place.kind.label.is_empty() {
                &place.name
            } else {
                &place.kind.label
            };
            let marking = working.initial.tokens(place.id);
            out.push_str(&format!(
                "    <place id=\"{ext}\" name=\"{}\" initialMarking=\"{marking}\"/>\n",
                xml_escape(label)
            ));
        }

        for transition in &working.net.transitions {
            let ext = IdMap::sanitize_id("t", &transition.name, transition.id.index(), &mut used);
            id_map.insert_transition(transition.id, &ext);
            let label = if transition.kind.label.is_empty() {
                &transition.name
            } else {
                &transition.kind.label
            };
            let urgent = transition.kind.timing.as_ref().is_some_and(|ts| ts.urgent);
            out.push_str(&format!(
                "    <transition id=\"{ext}\" name=\"{}\" urgent=\"{urgent}\"/>\n",
                xml_escape(label)
            ));
        }

        for arc in working.net.arcs() {
            if matches!(arc.direction, ArcDir::Reset | ArcDir::Broadcast { .. }) {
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
            let age = match arc.kind.timing.and_then(|at| at.age_interval) {
                Some(iv) => {
                    if !iv.is_valid() {
                        return Err(CodecError::InvalidModel {
                            detail: "arc has invalid age interval".to_string(),
                        });
                    }
                    Some(format_interval_std(iv))
                }
                None => None,
            };
            match arc.direction {
                ArcDir::Input => {
                    let insc = age.unwrap_or_else(|| "[0,inf)".to_string());
                    out.push_str(&format!(
                        "    <inputArc source=\"{p_ext}\" target=\"{t_ext}\" weight=\"{}\" inscription=\"{insc}\"/>\n",
                        arc.weight
                    ));
                }
                ArcDir::Output => {
                    out.push_str(&format!(
                        "    <outputArc source=\"{t_ext}\" target=\"{p_ext}\" weight=\"{}\"/>\n",
                        arc.weight
                    ));
                }
                ArcDir::Inhibitor => {
                    out.push_str(&format!(
                        "    <inhibitorArc source=\"{p_ext}\" target=\"{t_ext}\" weight=\"{}\"/>\n",
                        arc.weight
                    ));
                }
                ArcDir::Read => {
                    let insc = age.unwrap_or_else(|| "[0,inf)".to_string());
                    out.push_str(&format!(
                        "    <readArc source=\"{p_ext}\" target=\"{t_ext}\" weight=\"{}\" inscription=\"{insc}\"/>\n",
                        arc.weight
                    ));
                }
                ArcDir::Reset | ArcDir::Broadcast { .. } => unreachable!(),
            }
        }

        out.push_str("  </net>\n");
        out.push_str("</pnml>\n");
        Ok((out, id_map, report))
    }

    fn import(&self, input: &str) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError> {
        let roots = parse_xml(input).map_err(|detail| CodecError::ParseError {
            format: TAPAAL_FORMAT,
            detail,
        })?;
        let pnml = roots
            .iter()
            .find(|n| n.name == "pnml")
            .ok_or_else(|| CodecError::ParseError {
                format: TAPAAL_FORMAT,
                detail: "missing <pnml> root element".to_string(),
            })?;
        let net = pnml.child("net").ok_or_else(|| CodecError::ParseError {
            format: TAPAAL_FORMAT,
            detail: "missing <net> element inside <pnml>".to_string(),
        })?;

        let mut builder = UniversalBuilder::new();
        let mut id_map = IdMap::new();

        for place in net.children_named("place") {
            let ext = place.attr("id").ok_or_else(|| CodecError::ParseError {
                format: TAPAAL_FORMAT,
                detail: "<place> missing 'id' attribute".to_string(),
            })?;
            if ext.is_empty() {
                return Err(CodecError::ParseError {
                    format: TAPAAL_FORMAT,
                    detail: "<place> has empty 'id' attribute".to_string(),
                });
            }
            if id_map.place_id(ext).is_some() {
                return Err(CodecError::ParseError {
                    format: TAPAAL_FORMAT,
                    detail: format!("duplicate place id '{ext}'"),
                });
            }
            let label = place.attr("name").unwrap_or(ext);
            let marking = match place.attr("initialMarking") {
                Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                    format: TAPAAL_FORMAT,
                    detail: format!("invalid initialMarking '{raw}' on place '{ext}'"),
                })?,
                None => 0,
            };
            let pid = builder.add_labeled_place(ext, label, marking);
            id_map.insert_place(pid, ext);
        }

        for transition in net.children_named("transition") {
            let ext = transition.attr("id").ok_or_else(|| CodecError::ParseError {
                format: TAPAAL_FORMAT,
                detail: "<transition> missing 'id' attribute".to_string(),
            })?;
            if ext.is_empty() {
                return Err(CodecError::ParseError {
                    format: TAPAAL_FORMAT,
                    detail: "<transition> has empty 'id' attribute".to_string(),
                });
            }
            if id_map.transition_id(ext).is_some() {
                return Err(CodecError::ParseError {
                    format: TAPAAL_FORMAT,
                    detail: format!("duplicate transition id '{ext}'"),
                });
            }
            let label = transition.attr("name").unwrap_or(ext);
            let urgent = transition.attr("urgent") == Some("true");
            let tid = if urgent {
                builder.add_timed_transition(
                    ext,
                    label,
                    TimingSpec::interval(Interval::unbounded(0)).with_urgent(true),
                )
            } else {
                builder.add_labeled_transition(ext, label)
            };
            id_map.insert_transition(tid, ext);
        }

        for child in &net.children {
            match child.name.as_str() {
                "inputArc" | "readArc" => {
                    let source = child.attr("source").ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: format!("<{}> missing 'source'", child.name),
                    })?;
                    let target = child.attr("target").ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: format!("<{}> missing 'target'", child.name),
                    })?;
                    let pid = id_map.place_id(source).ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: format!("arc source '{source}' is not a known place"),
                    })?;
                    let tid = id_map
                        .transition_id(target)
                        .ok_or_else(|| CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: format!("arc target '{target}' is not a known transition"),
                        })?;
                    let weight = match child.attr("weight") {
                        Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: format!("invalid arc weight '{raw}'"),
                        })?,
                        None => 1,
                    };
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    let age = match child.attr("inscription") {
                        Some(raw) => Some(parse_interval_std(raw).map_err(|detail| {
                            CodecError::ParseError {
                                format: TAPAAL_FORMAT,
                                detail,
                            }
                        })?),
                        None => None,
                    };
                    let dir = if child.name == "readArc" {
                        ArcDir::Read
                    } else {
                        ArcDir::Input
                    };
                    let mut kind = UniversalArc::default();
                    if let Some(iv) = age {
                        kind = kind.with_timing(ArcTiming::age(iv));
                    }
                    builder.add_arc(pid, tid, dir, weight, kind);
                }
                "outputArc" => {
                    let source = child.attr("source").ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: "<outputArc> missing 'source'".to_string(),
                    })?;
                    let target = child.attr("target").ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: "<outputArc> missing 'target'".to_string(),
                    })?;
                    let tid = id_map
                        .transition_id(source)
                        .ok_or_else(|| CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: format!("outputArc source '{source}' is not a known transition"),
                        })?;
                    let pid = id_map.place_id(target).ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: format!("outputArc target '{target}' is not a known place"),
                    })?;
                    let weight = match child.attr("weight") {
                        Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: format!("invalid arc weight '{raw}'"),
                        })?,
                        None => 1,
                    };
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_output(tid, pid, weight);
                }
                "inhibitorArc" => {
                    let source = child.attr("source").ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: "<inhibitorArc> missing 'source'".to_string(),
                    })?;
                    let target = child.attr("target").ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: "<inhibitorArc> missing 'target'".to_string(),
                    })?;
                    let pid = id_map.place_id(source).ok_or_else(|| CodecError::ParseError {
                        format: TAPAAL_FORMAT,
                        detail: format!("inhibitorArc source '{source}' is not a known place"),
                    })?;
                    let tid = id_map
                        .transition_id(target)
                        .ok_or_else(|| CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: format!(
                                "inhibitorArc target '{target}' is not a known transition"
                            ),
                        })?;
                    let weight = match child.attr("weight") {
                        Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: format!("invalid arc weight '{raw}'"),
                        })?,
                        None => 1,
                    };
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: TAPAAL_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_inhibitor(pid, tid, weight);
                }
                _ => {}
            }
        }

        Ok((builder.build_model(), id_map, DegradationReport::new()))
    }
}
