//! LoLA `.lola` plain weighted P/T net format codec.

use std::collections::BTreeSet;

use crate::net::ArcDir;

use super::super::codec::{CodecError, ExternalCodec, IdMap};
use super::super::lpn::{UniversalBuilder, UniversalModel};
use super::super::profile::{DegradationReport, UnipnProfile};
use super::{FormatCaps, collect_export_degradations};

const LOLA_FORMAT: &str = "lola";

/// Codec for LoLA `.lola` files (plain weighted P/T nets).
#[derive(Clone, Copy, Debug, Default)]
pub struct LolaCodec;

fn strip_keyword<'a>(input: &'a str, kw: &str) -> Option<&'a str> {
    let after = input.strip_prefix(kw)?;
    match after.chars().next() {
        None => Some(after),
        Some(c) if c.is_ascii_whitespace() || c == ';' => Some(after),
        Some(_) => None,
    }
}

fn strip_comments(input: &str) -> Result<String, String> {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    for ch in input.chars() {
        match ch {
            '{' => depth += 1,
            '}' => {
                if depth == 0 {
                    return Err("unmatched '}' comment delimiter".to_string());
                }
                depth -= 1;
            }
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    if depth != 0 {
        return Err("unterminated '{' comment".to_string());
    }
    Ok(out)
}

fn parse_weighted_list(section: &str) -> Result<Vec<(&str, usize)>, String> {
    let mut items = Vec::new();
    for entry in section.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((name, count_s)) = entry.split_once(':') else {
            return Err(format!("expected 'place: weight', got '{entry}'"));
        };
        let count = count_s
            .trim()
            .parse::<usize>()
            .map_err(|_| format!("invalid weight '{count_s}' for '{name}'"))?;
        items.push((name.trim(), count));
    }
    Ok(items)
}

impl ExternalCodec for LolaCodec {
    fn format_id(&self) -> &'static str {
        LOLA_FORMAT
    }

    fn native_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN
    }

    fn export(
        &self,
        model: &UniversalModel,
    ) -> Result<(String, IdMap, DegradationReport), CodecError> {
        let caps = FormatCaps {
            pass: "export_lola",
            read_inhibitor: false,
            reset: false,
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

        if !working.net.places.is_empty() {
            let mut names = Vec::with_capacity(working.net.places.len());
            for place in &working.net.places {
                let ext = IdMap::sanitize_id("p", &place.name, place.id.index(), &mut used);
                id_map.insert_place(place.id, &ext);
                names.push(ext);
            }
            out.push_str(&format!("PLACE {};\n", names.join(", ")));

            let markings: Vec<String> = working
                .net
                .places
                .iter()
                .filter_map(|p| {
                    let count = working.initial.tokens(p.id);
                    if count > 0 {
                        Some(format!("{}: {count}", id_map.place_ext(p.id)?))
                    } else {
                        None
                    }
                })
                .collect();
            if !markings.is_empty() {
                out.push_str(&format!("MARKING {};\n", markings.join(", ")));
            }
        }

        for transition in &working.net.transitions {
            let ext = IdMap::sanitize_id("t", &transition.name, transition.id.index(), &mut used);
            id_map.insert_transition(transition.id, &ext);
            let mut consume = Vec::new();
            let mut produce = Vec::new();
            for arc in working.net.arcs_for(transition.id) {
                let Some(p_ext) = id_map.place_ext(arc.place) else {
                    return Err(CodecError::InvalidModel {
                        detail: format!("arc references unknown place {}", arc.place.index()),
                    });
                };
                match arc.direction {
                    ArcDir::Input => consume.push(format!("{p_ext}: {}", arc.weight)),
                    ArcDir::Output => produce.push(format!("{p_ext}: {}", arc.weight)),
                    ArcDir::Read | ArcDir::Inhibitor | ArcDir::Reset | ArcDir::Broadcast { .. } => {}
                }
            }
            out.push_str(&format!(
                "TRANSITION {ext} CONSUME {}; PRODUCE {};\n",
                consume.join(", "),
                produce.join(", ")
            ));
        }

        Ok((out, id_map, report))
    }

    fn import(&self, input: &str) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError> {
        let stripped = strip_comments(input).map_err(|detail| CodecError::ParseError {
            format: LOLA_FORMAT,
            detail,
        })?;
        let mut rest = stripped.trim();
        if rest.is_empty() {
            return Err(CodecError::ParseError {
                format: LOLA_FORMAT,
                detail: "empty LoLA input".to_string(),
            });
        }

        let mut builder = UniversalBuilder::new();
        let mut id_map = IdMap::new();

        while !rest.is_empty() {
            if let Some(after) = strip_keyword(rest, "PLACE") {
                let Some((body, tail)) = after.split_once(';') else {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: "PLACE section missing ';'".to_string(),
                    });
                };
                for raw in body.split(',') {
                    let ext = raw.trim();
                    if !ext.is_empty() {
                        if id_map.place_id(ext).is_some() {
                            return Err(CodecError::ParseError {
                                format: LOLA_FORMAT,
                                detail: format!("duplicate place id '{ext}'"),
                            });
                        }
                        let pid = builder.add_labeled_place(ext, ext, 0);
                        id_map.insert_place(pid, ext);
                    }
                }
                rest = tail.trim();
            } else if let Some(after) = strip_keyword(rest, "MARKING") {
                let Some((body, tail)) = after.split_once(';') else {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: "MARKING section missing ';'".to_string(),
                    });
                };
                let pairs = parse_weighted_list(body).map_err(|detail| CodecError::ParseError {
                    format: LOLA_FORMAT,
                    detail,
                })?;
                for (ext, count) in pairs {
                    let pid = id_map.place_id(ext).ok_or_else(|| CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: format!("MARKING references unknown place '{ext}'"),
                    })?;
                    builder.set_initial_tokens(pid, count);
                }
                rest = tail.trim();
            } else if let Some(after) = strip_keyword(rest, "TRANSITION") {
                let Some((consume_part, tail1)) = after.split_once(';') else {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: "TRANSITION missing ';' after CONSUME clause".to_string(),
                    });
                };
                let trimmed = consume_part.trim_start();
                let name_end = trimmed
                    .find(char::is_whitespace)
                    .unwrap_or(trimmed.len());
                let ext = &trimmed[..name_end];
                if ext.is_empty() {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: "TRANSITION missing name".to_string(),
                    });
                }
                let after_name = trimmed[name_end..].trim_start();
                let Some(consume_body) = strip_keyword(after_name, "CONSUME") else {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: "TRANSITION missing CONSUME keyword".to_string(),
                    });
                };
                if id_map.transition_id(ext).is_some() {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: format!("duplicate transition id '{ext}'"),
                    });
                }
                let tid = builder.add_labeled_transition(ext, ext);
                id_map.insert_transition(tid, ext);

                for (p_ext, w) in
                    parse_weighted_list(consume_body).map_err(|detail| CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail,
                    })?
                {
                    if w == 0 {
                        return Err(CodecError::ParseError {
                            format: LOLA_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    let pid = id_map.place_id(p_ext).ok_or_else(|| CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: format!("CONSUME references unknown place '{p_ext}'"),
                    })?;
                    builder.add_input(pid, tid, w);
                }

                let tail1 = tail1.trim();
                let Some(after_produce) = strip_keyword(tail1, "PRODUCE") else {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: "TRANSITION missing PRODUCE keyword".to_string(),
                    });
                };
                let Some((produce_body, tail2)) = after_produce.split_once(';') else {
                    return Err(CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: "PRODUCE clause missing ';'".to_string(),
                    });
                };
                for (p_ext, w) in
                    parse_weighted_list(produce_body).map_err(|detail| CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail,
                    })?
                {
                    if w == 0 {
                        return Err(CodecError::ParseError {
                            format: LOLA_FORMAT,
                            detail: "arc weight must be at least 1".to_string(),
                        });
                    }
                    let pid = id_map.place_id(p_ext).ok_or_else(|| CodecError::ParseError {
                        format: LOLA_FORMAT,
                        detail: format!("PRODUCE references unknown place '{p_ext}'"),
                    })?;
                    builder.add_output(tid, pid, w);
                }
                rest = tail2.trim();
            } else {
                return Err(CodecError::ParseError {
                    format: LOLA_FORMAT,
                    detail: format!("unexpected LoLA directive near '{rest}'"),
                });
            }
        }

        Ok((builder.build_model(), id_map, DegradationReport::new()))
    }
}
