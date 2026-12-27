//! ISO/IEC 15909-2 PNML (`ptnet` with read/inhibitor/reset arc extensions).

use std::collections::BTreeSet;

use crate::net::ArcDir;

use super::super::codec::{CodecError, ExternalCodec, IdMap};
use super::super::lpn::{UniversalBuilder, UniversalModel};
use super::super::profile::{DegradationReport, ProfileFlag, UnipnProfile};
use super::xml::{XmlNode, parse_xml, xml_escape};
use super::{FormatCaps, collect_export_degradations};

const PNML_FORMAT: &str = "pnml";
const PNML_PTNET_TYPE: &str = "http://www.pnml.org/version-2009/grammar/ptnet";

/// Codec for ISO/IEC 15909-2 PNML files with read, inhibitor, and reset arcs.
#[derive(Clone, Copy, Debug, Default)]
pub struct PnmlCodec;

impl ExternalCodec for PnmlCodec {
    fn format_id(&self) -> &'static str {
        PNML_FORMAT
    }

    fn native_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN | ProfileFlag::ExtendedArcs
    }

    fn export(
        &self,
        model: &UniversalModel,
    ) -> Result<(String, IdMap, DegradationReport), CodecError> {
        let caps = FormatCaps {
            pass: "export_pnml",
            read_inhibitor: true,
            reset: true,
            broadcast: false,
            priority: false,
            transition_time: false,
            arc_time: false,
            stochastic: false,
            age_memory: false,
            resampling: false,
            core: false,
            urgent: false,
        };
        let (working, report) = collect_export_degradations(model, caps);
        let mut id_map = IdMap::new();
        let mut used = BTreeSet::new();

        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        out.push_str("<pnml>\n");
        out.push_str(&format!("  <net id=\"unipn\" type=\"{PNML_PTNET_TYPE}\">\n"));
        out.push_str("    <page id=\"page0\">\n");

        for place in &working.net.places {
            let ext = IdMap::sanitize_id("p", &place.name, place.id.index(), &mut used);
            id_map.insert_place(place.id, &ext);
            let marking = working.initial.tokens(place.id);
            let label = if place.kind.label.is_empty() {
                &place.name
            } else {
                &place.kind.label
            };
            out.push_str(&format!("      <place id=\"{ext}\">\n"));
            out.push_str(&format!(
                "        <name><text>{}</text></name>\n",
                xml_escape(label)
            ));
            out.push_str(&format!(
                "        <initialMarking><text>{marking}</text></initialMarking>\n"
            ));
            out.push_str("      </place>\n");
        }

        for transition in &working.net.transitions {
            let ext = IdMap::sanitize_id("t", &transition.name, transition.id.index(), &mut used);
            id_map.insert_transition(transition.id, &ext);
            let label = if transition.kind.label.is_empty() {
                &transition.name
            } else {
                &transition.kind.label
            };
            out.push_str(&format!("      <transition id=\"{ext}\">\n"));
            out.push_str(&format!(
                "        <name><text>{}</text></name>\n",
                xml_escape(label)
            ));
            out.push_str("      </transition>\n");
        }

        for (idx, arc) in working.net.arcs().iter().enumerate() {
            if matches!(arc.direction, ArcDir::Broadcast { .. }) {
                continue;
            }
            let Some(p_ext) = id_map.place_ext(arc.place) else {
                return Err(CodecError::InvalidModel {
                    detail: format!("arc {idx} references unknown place {}", arc.place.index()),
                });
            };
            let Some(t_ext) = id_map.transition_ext(arc.transition) else {
                return Err(CodecError::InvalidModel {
                    detail: format!(
                        "arc {idx} references unknown transition {}",
                        arc.transition.index()
                    ),
                });
            };
            let (source, target, arc_type) = match arc.direction {
                ArcDir::Input => (p_ext, t_ext, None),
                ArcDir::Output => (t_ext, p_ext, None),
                ArcDir::Read => (p_ext, t_ext, Some("read")),
                ArcDir::Inhibitor => (p_ext, t_ext, Some("inhibitor")),
                ArcDir::Reset => (p_ext, t_ext, Some("reset")),
                ArcDir::Broadcast { .. } => unreachable!(),
            };
            out.push_str(&format!(
                "      <arc id=\"a{idx}\" source=\"{source}\" target=\"{target}\">\n"
            ));
            out.push_str(&format!(
                "        <inscription><text>{}</text></inscription>\n",
                arc.weight
            ));
            if let Some(kind) = arc_type {
                out.push_str(&format!("        <type value=\"{kind}\"/>\n"));
            }
            out.push_str("      </arc>\n");
        }

        out.push_str("    </page>\n");
        out.push_str("  </net>\n");
        out.push_str("</pnml>\n");
        Ok((out, id_map, report))
    }

    fn import(&self, input: &str) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError> {
        let roots = parse_xml(input).map_err(|detail| CodecError::ParseError {
            format: PNML_FORMAT,
            detail,
        })?;
        let pnml = roots
            .iter()
            .find(|n| n.name == "pnml")
            .ok_or_else(|| CodecError::ParseError {
                format: PNML_FORMAT,
                detail: "missing <pnml> root element".to_string(),
            })?;
        let net = pnml.child("net").ok_or_else(|| CodecError::ParseError {
            format: PNML_FORMAT,
            detail: "missing <net> element inside <pnml>".to_string(),
        })?;

        let mut containers: Vec<&XmlNode> = net.children_named("page").collect();
        if containers.is_empty() {
            containers.push(net);
        }

        let mut builder = UniversalBuilder::new();
        let mut id_map = IdMap::new();
        for container in &containers {
            for place in container.children_named("place") {
                let ext = place.attr("id").ok_or_else(|| CodecError::ParseError {
                    format: PNML_FORMAT,
                    detail: "<place> missing 'id' attribute".to_string(),
                })?;
                if ext.is_empty() {
                    return Err(CodecError::ParseError {
                        format: PNML_FORMAT,
                        detail: "<place> has empty 'id' attribute".to_string(),
                    });
                }
                if id_map.place_id(ext).is_some() || id_map.transition_id(ext).is_some() {
                    return Err(CodecError::ParseError {
                        format: PNML_FORMAT,
                        detail: format!("duplicate PNML node id '{ext}'"),
                    });
                }
                let label = place
                    .child_text_nested("name", "text")
                    .unwrap_or_else(|| ext.to_string());
                let marking = match place.child_text_nested("initialMarking", "text") {
                    Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                        format: PNML_FORMAT,
                        detail: format!("invalid initialMarking '{raw}' on place '{ext}'"),
                    })?,
                    None => 0,
                };
                let pid = builder.add_labeled_place(ext, label, marking);
                id_map.insert_place(pid, ext);
            }
            for transition in container.children_named("transition") {
                let ext = transition.attr("id").ok_or_else(|| CodecError::ParseError {
                    format: PNML_FORMAT,
                    detail: "<transition> missing 'id' attribute".to_string(),
                })?;
                if ext.is_empty() {
                    return Err(CodecError::ParseError {
                        format: PNML_FORMAT,
                        detail: "<transition> has empty 'id' attribute".to_string(),
                    });
                }
                if id_map.transition_id(ext).is_some() || id_map.place_id(ext).is_some() {
                    return Err(CodecError::ParseError {
                        format: PNML_FORMAT,
                        detail: format!("duplicate PNML node id '{ext}'"),
                    });
                }
                let label = transition
                    .child_text_nested("name", "text")
                    .unwrap_or_else(|| ext.to_string());
                let tid = builder.add_labeled_transition(ext, label);
                id_map.insert_transition(tid, ext);
            }
        }

        for container in &containers {
            for arc in container.children_named("arc") {
                let source = arc.attr("source").ok_or_else(|| CodecError::ParseError {
                    format: PNML_FORMAT,
                    detail: "<arc> missing 'source' attribute".to_string(),
                })?;
                let target = arc.attr("target").ok_or_else(|| CodecError::ParseError {
                    format: PNML_FORMAT,
                    detail: "<arc> missing 'target' attribute".to_string(),
                })?;
                let weight = match arc.child_text_nested("inscription", "text") {
                    Some(raw) => raw.parse::<usize>().map_err(|_| CodecError::ParseError {
                        format: PNML_FORMAT,
                        detail: format!("invalid inscription weight '{raw}'"),
                    })?,
                    None => 1,
                };
                let arc_type = arc
                    .child("type")
                    .and_then(|t| t.attr("value"))
                    .unwrap_or("normal");

                match arc_type {
                    "read" | "test" => {
                        if weight == 0 {
                            return Err(CodecError::ParseError {
                                format: PNML_FORMAT,
                                detail: "arc weight must be at least 1".to_string(),
                            });
                        }
                        let pid = id_map.place_id(source).ok_or_else(|| CodecError::ParseError {
                            format: PNML_FORMAT,
                            detail: format!("read arc source '{source}' is not a known place"),
                        })?;
                        let tid = id_map.transition_id(target).ok_or_else(|| {
                            CodecError::ParseError {
                                format: PNML_FORMAT,
                                detail: format!(
                                    "read arc target '{target}' is not a known transition"
                                ),
                            }
                        })?;
                        builder.add_read(pid, tid, weight);
                    }
                    "inhibitor" => {
                        if weight == 0 {
                            return Err(CodecError::ParseError {
                                format: PNML_FORMAT,
                                detail: "arc weight must be at least 1".to_string(),
                            });
                        }
                        let pid = id_map.place_id(source).ok_or_else(|| CodecError::ParseError {
                            format: PNML_FORMAT,
                            detail: format!("inhibitor arc source '{source}' is not a known place"),
                        })?;
                        let tid = id_map.transition_id(target).ok_or_else(|| {
                            CodecError::ParseError {
                                format: PNML_FORMAT,
                                detail: format!(
                                    "inhibitor arc target '{target}' is not a known transition"
                                ),
                            }
                        })?;
                        builder.add_inhibitor(pid, tid, weight);
                    }
                    "reset" => {
                        let pid = id_map.place_id(source).ok_or_else(|| CodecError::ParseError {
                            format: PNML_FORMAT,
                            detail: format!("reset arc source '{source}' is not a known place"),
                        })?;
                        let tid = id_map.transition_id(target).ok_or_else(|| {
                            CodecError::ParseError {
                                format: PNML_FORMAT,
                                detail: format!(
                                    "reset arc target '{target}' is not a known transition"
                                ),
                            }
                        })?;
                        builder.add_reset(pid, tid);
                    }
                    "normal" => {
                        if weight == 0 {
                            return Err(CodecError::ParseError {
                                format: PNML_FORMAT,
                                detail: "arc weight must be at least 1".to_string(),
                            });
                        }
                        if let (Some(pid), Some(tid)) =
                            (id_map.place_id(source), id_map.transition_id(target))
                        {
                            builder.add_input(pid, tid, weight);
                        } else if let (Some(tid), Some(pid)) =
                            (id_map.transition_id(source), id_map.place_id(target))
                        {
                            builder.add_output(tid, pid, weight);
                        } else {
                            return Err(CodecError::ParseError {
                                format: PNML_FORMAT,
                                detail: format!(
                                    "arc endpoints ('{source}' -> '{target}') do not connect a place and a transition"
                                ),
                            });
                        }
                    }
                    other => {
                        return Err(CodecError::ParseError {
                            format: PNML_FORMAT,
                            detail: format!("unsupported PNML arc type '{other}'"),
                        });
                    }
                }
            }
        }

        Ok((builder.build_model(), id_map, DegradationReport::new()))
    }
}
