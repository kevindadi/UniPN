//! ORIS / SIRIO Stochastic Time Petri Net XML format codec.

use std::collections::BTreeSet;

use crate::net::ArcDir;
use super::super::interval::{Interval, UpperBound};

use super::super::codec::{CodecError, ExternalCodec, IdMap};
use super::super::gtspn::{ClockPolicy, Distribution, TimingSpec};
use super::super::lpn::{UniversalBuilder, UniversalModel};
use super::super::profile::{DegradationReport, ProfileFlag, UnipnProfile};
use super::xml::{XmlNode, parse_xml, xml_escape};
use super::{FormatCaps, collect_export_degradations, format_interval_std, parse_interval_std, parse_upper_bound};

const ORIS_FORMAT: &str = "oris";

/// Codec for ORIS / SIRIO Stochastic Time Petri Net XML interchange files.
#[derive(Clone, Copy, Debug, Default)]
pub struct OrisCodec;

fn format_distribution(dist: &Distribution) -> String {
    match dist {
        Distribution::Immediate { weight, priority } => format!(
            "<distribution type=\"IMM\" weight=\"{weight}\" priority=\"{priority}\"/>"
        ),
        Distribution::Deterministic { delay } => {
            format!("<distribution type=\"DET\" delay=\"{delay}\"/>")
        }
        Distribution::Exponential { rate } => {
            format!("<distribution type=\"EXP\" rate=\"{rate}\"/>")
        }
        Distribution::Uniform { lo, hi } => {
            format!("<distribution type=\"UNI\" lo=\"{lo}\" hi=\"{hi}\"/>")
        }
        Distribution::Erlang { stages, rate } => {
            format!("<distribution type=\"ERLANG\" stages=\"{stages}\" rate=\"{rate}\"/>")
        }
        Distribution::ExpPolynomial { support, formula } => format!(
            "<distribution type=\"EXPPOLY\" support=\"{}\" formula=\"{}\"/>",
            format_interval_std(*support),
            xml_escape(formula)
        ),
        Distribution::General {
            support,
            kind,
            params_json,
        } => format!(
            "<distribution type=\"GENERAL\" support=\"{}\" kind=\"{}\" params=\"{}\"/>",
            format_interval_std(*support),
            xml_escape(kind),
            xml_escape(params_json)
        ),
    }
}

fn parse_f64_attr(node: &XmlNode, name: &str) -> Result<f64, CodecError> {
    let raw = node.attr(name).ok_or_else(|| CodecError::ParseError {
        format: ORIS_FORMAT,
        detail: format!("<distribution> missing '{name}' attribute"),
    })?;
    raw.parse::<f64>().map_err(|_| CodecError::ParseError {
        format: ORIS_FORMAT,
        detail: format!("invalid float '{raw}' for '{name}'"),
    })
}

fn parse_distribution(node: &XmlNode, default_imm_priority: i32) -> Result<Distribution, CodecError> {
    let ty = node.attr("type").ok_or_else(|| CodecError::ParseError {
        format: ORIS_FORMAT,
        detail: "<distribution> missing 'type' attribute".to_string(),
    })?;
    let dist = match ty {
        "IMM" => {
            let weight = parse_f64_attr(node, "weight")?;
            let priority = match node.attr("priority") {
                Some(raw) => raw.parse::<i32>().map_err(|_| CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("invalid priority '{raw}'"),
                })?,
                None => default_imm_priority,
            };
            Distribution::Immediate { weight, priority }
        }
        "DET" => Distribution::Deterministic {
            delay: parse_f64_attr(node, "delay")?,
        },
        "EXP" => Distribution::Exponential {
            rate: parse_f64_attr(node, "rate")?,
        },
        "UNI" => Distribution::Uniform {
            lo: parse_f64_attr(node, "lo")?,
            hi: parse_f64_attr(node, "hi")?,
        },
        "ERLANG" => {
            let raw_stages = node.attr("stages").ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "<distribution type=\"ERLANG\"> missing 'stages'".to_string(),
            })?;
            let stages = raw_stages.parse::<u32>().map_err(|_| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: format!("invalid Erlang stages '{raw_stages}'"),
            })?;
            Distribution::Erlang {
                stages,
                rate: parse_f64_attr(node, "rate")?,
            }
        }
        "EXPPOLY" => {
            let support_raw = node.attr("support").ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "<distribution type=\"EXPPOLY\"> missing 'support'".to_string(),
            })?;
            let support = parse_interval_std(support_raw).map_err(|detail| {
                CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail,
                }
            })?;
            let formula = node.attr("formula").unwrap_or("").to_string();
            Distribution::ExpPolynomial { support, formula }
        }
        "GENERAL" => {
            let support_raw = node.attr("support").ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "<distribution type=\"GENERAL\"> missing 'support'".to_string(),
            })?;
            let support = parse_interval_std(support_raw).map_err(|detail| {
                CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail,
                }
            })?;
            let kind = node.attr("kind").unwrap_or("").to_string();
            let params_json = node.attr("params").unwrap_or("{}").to_string();
            Distribution::General {
                support,
                kind,
                params_json,
            }
        }
        other => {
            return Err(CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: format!("unsupported ORIS distribution type '{other}'"),
            });
        }
    };
    dist.validate().map_err(|e| CodecError::ParseError {
        format: ORIS_FORMAT,
        detail: e.to_string(),
    })?;
    Ok(dist)
}

impl ExternalCodec for OrisCodec {
    fn format_id(&self) -> &'static str {
        ORIS_FORMAT
    }

    fn native_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN
            | ProfileFlag::ExtendedArcs
            | ProfileFlag::Priority
            | ProfileFlag::Time
            | ProfileFlag::Stochastic
    }

    fn export(
        &self,
        model: &UniversalModel,
    ) -> Result<(String, IdMap, DegradationReport), CodecError> {
        let caps = FormatCaps {
            pass: "export_oris",
            read_inhibitor: true,
            reset: true,
            broadcast: false,
            priority: true,
            transition_time: true,
            arc_time: false,
            stochastic: true,
            age_memory: true,
            resampling: true,
            core: false,
            urgent: false,
        };
        let (working, report) = collect_export_degradations(model, caps);
        let mut id_map = IdMap::new();
        let mut used = BTreeSet::new();
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<tpn name=\"unipn\">\n");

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
                "  <place id=\"{ext}\" label=\"{}\" marking=\"{marking}\"/>\n",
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
            let (interval, policy, dist) = match &transition.kind.timing {
                Some(ts) => {
                    ts.validate().map_err(|e| CodecError::InvalidModel {
                        detail: format!(
                            "transition '{}' has invalid timing or distribution: {e}",
                            transition.name
                        ),
                    })?;
                    (ts.interval, ts.policy, ts.distribution.as_ref())
                }
                None => (Interval::unbounded(0), ClockPolicy::EnablingMemory, None),
            };
            let policy_str = match policy {
                ClockPolicy::EnablingMemory => "ENABLING",
                ClockPolicy::AgeMemory => "AGE",
                ClockPolicy::Resampling => "RESAMPLING",
            };
            let (lft, lft_open) = match interval.upper {
                UpperBound::Infinity => ("inf".to_string(), true),
                UpperBound::Finite { value, open } => (value.to_string(), open),
            };
            if let Some(d) = dist {
                out.push_str(&format!(
                    "  <transition id=\"{ext}\" label=\"{}\" priority=\"{}\" policy=\"{policy_str}\" eft=\"{}\" lft=\"{lft}\" eft_open=\"{}\" lft_open=\"{lft_open}\">\n",
                    xml_escape(label),
                    transition.kind.priority,
                    interval.lower,
                    interval.lower_open
                ));
                out.push_str(&format!("    {}\n", format_distribution(d)));
                out.push_str("  </transition>\n");
            } else {
                out.push_str(&format!(
                    "  <transition id=\"{ext}\" label=\"{}\" priority=\"{}\" policy=\"{policy_str}\" eft=\"{}\" lft=\"{lft}\" eft_open=\"{}\" lft_open=\"{lft_open}\"/>\n",
                    xml_escape(label),
                    transition.kind.priority,
                    interval.lower,
                    interval.lower_open
                ));
            }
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
                ArcDir::Input => "input",
                ArcDir::Output => "output",
                ArcDir::Read => "read",
                ArcDir::Inhibitor => "inhibitor",
                ArcDir::Reset => "reset",
                ArcDir::Broadcast { .. } => unreachable!(),
            };
            out.push_str(&format!(
                "  <arc place=\"{p_ext}\" transition=\"{t_ext}\" kind=\"{kind}\" weight=\"{}\"/>\n",
                arc.weight
            ));
        }

        out.push_str("</tpn>\n");
        Ok((out, id_map, report))
    }

    fn import(&self, input: &str) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError> {
        let roots = parse_xml(input).map_err(|detail| CodecError::ParseError {
            format: ORIS_FORMAT,
            detail,
        })?;
        let tpn = roots
            .iter()
            .find(|n| n.name == "tpn")
            .ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "missing <tpn> root element".to_string(),
            })?;

        let mut builder = UniversalBuilder::new();
        let mut id_map = IdMap::new();

        for place in tpn.children_named("place") {
            let ext = place.attr("id").ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "<place> missing 'id' attribute".to_string(),
            })?;
            if ext.is_empty() {
                return Err(CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: "<place> has empty 'id' attribute".to_string(),
                });
            }
            if id_map.place_id(ext).is_some() {
                return Err(CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("duplicate place id '{ext}'"),
                });
            }
            let label = place.attr("label").unwrap_or(ext);
            let marking = match place.attr("marking") {
                Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("invalid marking '{raw}' on place '{ext}'"),
                })?,
                None => 0,
            };
            let pid = builder.add_labeled_place(ext, label, marking);
            id_map.insert_place(pid, ext);
        }

        for transition in tpn.children_named("transition") {
            let ext = transition.attr("id").ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "<transition> missing 'id' attribute".to_string(),
            })?;
            if ext.is_empty() {
                return Err(CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: "<transition> has empty 'id' attribute".to_string(),
                });
            }
            if id_map.transition_id(ext).is_some() {
                return Err(CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("duplicate transition id '{ext}'"),
                });
            }
            let label = transition.attr("label").unwrap_or(ext);
            let has_eft = transition.attr("eft").is_some();
            let has_lft = transition.attr("lft").is_some();
            let eft = match transition.attr("eft") {
                Some(raw) => raw.parse::<u64>().map_err(|_| CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("invalid eft '{raw}' on transition '{ext}'"),
                })?,
                None => 0,
            };
            let eft_open = transition.attr("eft_open") == Some("true");
            let lft_open = transition.attr("lft_open") == Some("true");
            let upper = match transition.attr("lft") {
                Some(raw) => parse_upper_bound(raw, lft_open).map_err(|detail| {
                    CodecError::ParseError {
                        format: ORIS_FORMAT,
                        detail,
                    }
                })?,
                None => UpperBound::Infinity,
            };
            let explicit_interval = Interval::new(eft, eft_open, upper).map_err(|e| {
                CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("invalid interval on transition '{ext}': {e:?}"),
                }
            })?;
            let policy = match transition.attr("policy").unwrap_or("ENABLING") {
                "ENABLING" => ClockPolicy::EnablingMemory,
                "AGE" => ClockPolicy::AgeMemory,
                "RESAMPLING" => ClockPolicy::Resampling,
                other => {
                    return Err(CodecError::ParseError {
                        format: ORIS_FORMAT,
                        detail: format!("unsupported ORIS policy '{other}'"),
                    });
                }
            };
            let explicit_priority = match transition.attr("priority") {
                Some(raw) => Some(raw.parse::<i32>().map_err(|_| CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("invalid priority '{raw}' on transition '{ext}'"),
                })?),
                None => None,
            };
            let mut timing = TimingSpec::interval(explicit_interval).with_policy(policy);
            if let Some(dist_node) = transition.child("distribution") {
                let dist = parse_distribution(dist_node, explicit_priority.unwrap_or(0))?;
                if !has_eft
                    && !has_lft
                    && let Ok((support, _)) = dist.support_enclosure()
                {
                    timing.interval = support;
                }
                timing = timing.with_distribution(dist);
            }
            let tid = builder.add_timed_transition(ext, label, timing);
            if let Some(prio) = explicit_priority {
                builder.net_mut().transitions[tid.index()].kind.priority = prio;
            }
            id_map.insert_transition(tid, ext);
        }

        for arc in tpn.children_named("arc") {
            let p_ext = arc.attr("place").ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "<arc> missing 'place' attribute".to_string(),
            })?;
            let t_ext = arc.attr("transition").ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: "<arc> missing 'transition' attribute".to_string(),
            })?;
            let pid = id_map.place_id(p_ext).ok_or_else(|| CodecError::ParseError {
                format: ORIS_FORMAT,
                detail: format!("arc references unknown place '{p_ext}'"),
            })?;
            let tid = id_map
                .transition_id(t_ext)
                .ok_or_else(|| CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("arc references unknown transition '{t_ext}'"),
                })?;
            let weight = match arc.attr("weight") {
                Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                    format: ORIS_FORMAT,
                    detail: format!("invalid arc weight '{raw}'"),
                })?,
                None => 1,
            };
            match arc.attr("kind").unwrap_or("input") {
                "input" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ORIS_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_input(pid, tid, weight);
                }
                "output" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ORIS_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_output(tid, pid, weight);
                }
                "read" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ORIS_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_read(pid, tid, weight);
                }
                "inhibitor" => {
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: ORIS_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    builder.add_inhibitor(pid, tid, weight);
                }
                "reset" => builder.add_reset(pid, tid),
                other => {
                    return Err(CodecError::ParseError {
                        format: ORIS_FORMAT,
                        detail: format!("unsupported ORIS arc kind '{other}'"),
                    });
                }
            }
        }

        Ok((builder.build_model(), id_map, DegradationReport::new()))
    }
}
