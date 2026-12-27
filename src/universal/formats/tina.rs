//! LAAS-CNRS Tina `.net` format codec (dense intervals, read/inhibitor arcs).

use std::collections::BTreeSet;

use crate::net::ArcDir;
use super::super::interval::{Interval, UpperBound};

use super::super::codec::{CodecError, ExternalCodec, IdMap};
use super::super::gtspn::TimingSpec;
use super::super::lpn::{UniversalBuilder, UniversalModel};
use super::super::profile::{DegradationReport, ProfileFlag, UnipnProfile};
use super::{FormatCaps, collect_export_degradations, parse_interval_std};

const TINA_FORMAT: &str = "tina";

/// Codec for LAAS-CNRS Tina `.net` files.
#[derive(Clone, Copy, Debug, Default)]
pub struct TinaCodec;

fn format_tina_interval(interval: Interval) -> String {
    let left = if interval.lower_open { ']' } else { '[' };
    match interval.upper {
        UpperBound::Infinity => format!("{left}{},w[", interval.lower),
        UpperBound::Finite { value, open } => {
            let right = if open { '[' } else { ']' };
            format!("{left}{},{value}{right}", interval.lower)
        }
    }
}

fn parse_arc_endpoint(token: &str) -> Result<(&str, ArcDir, usize), String> {
    let (place, dir, weight) = if let Some((place, rest)) = token.split_once("?-") {
        let weight = if rest.is_empty() {
            1
        } else {
            rest.parse::<usize>()
                .map_err(|_| format!("invalid inhibitor arc weight '{rest}'"))?
        };
        (place, ArcDir::Inhibitor, weight)
    } else if let Some((place, rest)) = token.split_once('?') {
        let weight = if rest.is_empty() {
            1
        } else {
            rest.parse::<usize>()
                .map_err(|_| format!("invalid read arc weight '{rest}'"))?
        };
        (place, ArcDir::Read, weight)
    } else if let Some((place, rest)) = token.split_once('*') {
        let weight = rest
            .parse::<usize>()
            .map_err(|_| format!("invalid arc weight '{rest}'"))?;
        (place, ArcDir::Input, weight)
    } else {
        (token, ArcDir::Input, 1)
    };
    if place.is_empty() {
        return Err("arc endpoint has empty place id".to_string());
    }
    if weight == 0 {
        return Err("arc weight must be at least 1".to_string());
    }
    Ok((place, dir, weight))
}

impl ExternalCodec for TinaCodec {
    fn format_id(&self) -> &'static str {
        TINA_FORMAT
    }

    fn native_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN | ProfileFlag::ExtendedArcs | ProfileFlag::Time
    }

    fn export(
        &self,
        model: &UniversalModel,
    ) -> Result<(String, IdMap, DegradationReport), CodecError> {
        let caps = FormatCaps {
            pass: "export_tina",
            read_inhibitor: true,
            reset: false,
            broadcast: false,
            priority: false,
            transition_time: true,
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

        for place in &working.net.places {
            let ext = IdMap::sanitize_id("p", &place.name, place.id.index(), &mut used);
            id_map.insert_place(place.id, &ext);
            let marking = working.initial.tokens(place.id);
            if marking > 0 {
                out.push_str(&format!("pl {ext} ({marking})\n"));
            } else {
                out.push_str(&format!("pl {ext}\n"));
            }
        }

        for transition in &working.net.transitions {
            let ext = IdMap::sanitize_id("t", &transition.name, transition.id.index(), &mut used);
            id_map.insert_transition(transition.id, &ext);
            let interval = match &transition.kind.timing {
                Some(ts) => {
                    if !ts.interval.is_valid() {
                        return Err(CodecError::InvalidModel {
                            detail: format!(
                                "transition '{}' has invalid firing interval",
                                transition.name
                            ),
                        });
                    }
                    ts.interval
                }
                None => Interval::unbounded(0),
            };
            let mut pre = Vec::new();
            let mut post = Vec::new();
            for arc in working.net.arcs_for(transition.id) {
                let Some(p_ext) = id_map.place_ext(arc.place) else {
                    return Err(CodecError::InvalidModel {
                        detail: format!("arc references unknown place {}", arc.place.index()),
                    });
                };
                match arc.direction {
                    ArcDir::Input => {
                        if arc.weight == 1 {
                            pre.push(p_ext.to_string());
                        } else {
                            pre.push(format!("{p_ext}*{}", arc.weight));
                        }
                    }
                    ArcDir::Read => pre.push(format!("{p_ext}?{}", arc.weight)),
                    ArcDir::Inhibitor => pre.push(format!("{p_ext}?-{}", arc.weight)),
                    ArcDir::Output => {
                        if arc.weight == 1 {
                            post.push(p_ext.to_string());
                        } else {
                            post.push(format!("{p_ext}*{}", arc.weight));
                        }
                    }
                    ArcDir::Reset | ArcDir::Broadcast { .. } => {}
                }
            }
            out.push_str(&format!(
                "tr {ext} {} {} -> {}\n",
                format_tina_interval(interval),
                pre.join(" "),
                post.join(" ")
            ));
        }

        Ok((out, id_map, report))
    }

    fn import(&self, input: &str) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError> {
        let mut builder = UniversalBuilder::new();
        let mut id_map = IdMap::new();
        let mut parsed_any = false;

        for (line_no, raw_line) in input.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.splitn(2, char::is_whitespace);
            let directive = parts.next().unwrap_or("");
            let rest = parts.next().unwrap_or("").trim();
            if directive == "pl" {
                parsed_any = true;
                let (ext, marking) = if let Some((name, m_part)) = rest.split_once('(') {
                    let m_str = m_part
                        .trim()
                        .strip_suffix(')')
                        .ok_or_else(|| CodecError::ParseError {
                            format: TINA_FORMAT,
                            detail: format!("line {}: unclosed marking parenthesis", line_no + 1),
                        })?;
                    let count = m_str.trim().parse::<usize>().map_err(|_| CodecError::ParseError {
                        format: TINA_FORMAT,
                        detail: format!("line {}: invalid marking '{m_str}'", line_no + 1),
                    })?;
                    (name.trim(), count)
                } else {
                    (rest, 0)
                };
                if ext.is_empty() || ext.contains(char::is_whitespace) {
                    return Err(CodecError::ParseError {
                        format: TINA_FORMAT,
                        detail: format!("line {}: invalid place id '{ext}'", line_no + 1),
                    });
                }
                if id_map.place_id(ext).is_some() {
                    return Err(CodecError::ParseError {
                        format: TINA_FORMAT,
                        detail: format!("line {}: duplicate place id '{ext}'", line_no + 1),
                    });
                }
                let pid = builder.add_labeled_place(ext, ext, marking);
                id_map.insert_place(pid, ext);
            } else if directive == "tr" {
                parsed_any = true;
                let (lhs, rhs) = rest.split_once("->").ok_or_else(|| CodecError::ParseError {
                    format: TINA_FORMAT,
                    detail: format!("line {}: transition missing '->'", line_no + 1),
                })?;
                let mut tokens = lhs.split_whitespace();
                let ext = tokens.next().ok_or_else(|| CodecError::ParseError {
                    format: TINA_FORMAT,
                    detail: format!("line {}: missing transition id", line_no + 1),
                })?;
                if id_map.transition_id(ext).is_some() {
                    return Err(CodecError::ParseError {
                        format: TINA_FORMAT,
                        detail: format!("line {}: duplicate transition id '{ext}'", line_no + 1),
                    });
                }
                let mut timing = None;
                let mut pre_tokens = Vec::new();
                for tok in tokens {
                    if timing.is_none()
                        && (tok.starts_with('[') || tok.starts_with(']') || tok.starts_with('('))
                        && tok.contains(',')
                    {
                        let interval = parse_interval_std(tok).map_err(|detail| {
                            CodecError::ParseError {
                                format: TINA_FORMAT,
                                detail: format!("line {}: {detail}", line_no + 1),
                            }
                        })?;
                        timing = Some(TimingSpec::interval(interval));
                    } else {
                        pre_tokens.push(tok);
                    }
                }
                let tid = if let Some(ts) = timing {
                    builder.add_timed_transition(ext, ext, ts)
                } else {
                    builder.add_labeled_transition(ext, ext)
                };
                id_map.insert_transition(tid, ext);

                for tok in pre_tokens {
                    let (p_ext, dir, weight) = parse_arc_endpoint(tok).map_err(|detail| {
                        CodecError::ParseError {
                            format: TINA_FORMAT,
                            detail: format!("line {}: {detail}", line_no + 1),
                        }
                    })?;
                    let pid = id_map.place_id(p_ext).ok_or_else(|| CodecError::ParseError {
                        format: TINA_FORMAT,
                        detail: format!("line {}: unknown place '{p_ext}'", line_no + 1),
                    })?;
                    match dir {
                        ArcDir::Input => builder.add_input(pid, tid, weight),
                        ArcDir::Read => builder.add_read(pid, tid, weight),
                        ArcDir::Inhibitor => builder.add_inhibitor(pid, tid, weight),
                        _ => unreachable!(),
                    }
                }

                for tok in rhs.split_whitespace() {
                    let (p_ext, weight) = if let Some((place, w)) = tok.split_once('*') {
                        let parsed = w.parse::<usize>().map_err(|_| CodecError::ParseError {
                            format: TINA_FORMAT,
                            detail: format!("line {}: invalid output weight '{w}'", line_no + 1),
                        })?;
                        (place, parsed)
                    } else {
                        (tok, 1)
                    };
                    if p_ext.is_empty() {
                        return Err(CodecError::ParseError {
                            format: TINA_FORMAT,
                            detail: format!("line {}: output arc has empty place id", line_no + 1),
                        });
                    }
                    if weight == 0 {
                        return Err(CodecError::ParseError {
                            format: TINA_FORMAT,
                            detail: format!("line {}: arc weight must be at least 1", line_no + 1),
                        });
                    }
                    let pid = id_map.place_id(p_ext).ok_or_else(|| CodecError::ParseError {
                        format: TINA_FORMAT,
                        detail: format!("line {}: unknown place '{p_ext}'", line_no + 1),
                    })?;
                    builder.add_output(tid, pid, weight);
                }
            } else {
                return Err(CodecError::ParseError {
                    format: TINA_FORMAT,
                    detail: format!("line {}: unrecognized directive '{line}'", line_no + 1),
                });
            }
        }

        if !parsed_any {
            return Err(CodecError::ParseError {
                format: TINA_FORMAT,
                detail: "empty Tina .net input".to_string(),
            });
        }
        Ok((builder.build_model(), id_map, DegradationReport::new()))
    }
}
