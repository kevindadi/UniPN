//! Versioned lossless `unipn-model/3` JSON codec (enabled by feature `json`).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::net::NodeLabel;

use super::super::codec::{CodecError, ExternalCodec, IdMap, UNIPN_MODEL_SCHEMA, UnipnJsonEnvelope};
use super::super::lpn::UniversalModel;
use super::super::profile::{DegradationReport, ProfileFlag, UnipnProfile};

/// Lossless JSON codec serializing [`UnipnJsonEnvelope`] (`unipn-model/3`).
#[derive(Clone, Copy, Debug, Default)]
pub struct JsonCodec;

#[derive(Serialize)]
#[serde(bound(
    serialize = "PL: Serialize, TL: Serialize, PE: Serialize, TE: Serialize, AE: Serialize",
))]
struct UnipnJsonEnvelopeRef<'a, PL, TL, PE, TE, AE> {
    schema: &'static str,
    model: &'a UniversalModel<PL, TL, PE, TE, AE>,
}

impl JsonCodec {
    /// Losslessly export a strongly-typed [`UniversalModel`] without erasing
    /// domain labels or custom extensions.
    pub fn export_typed<PL, TL, PE, TE, AE>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
    ) -> Result<(String, IdMap, DegradationReport), CodecError>
    where
        PL: Serialize + NodeLabel,
        TL: Serialize + NodeLabel,
        PE: Serialize,
        TE: Serialize,
        AE: Serialize,
    {
        model.validate().map_err(|err| CodecError::InvalidModel {
            detail: err.to_string(),
        })?;
        let id_map = build_json_id_map(model);
        let envelope = UnipnJsonEnvelopeRef {
            schema: UNIPN_MODEL_SCHEMA,
            model,
        };
        let encoded = serde_json::to_string_pretty(&envelope).map_err(|err| {
            CodecError::InvalidModel {
                detail: err.to_string(),
            }
        })?;
        Ok((encoded, id_map, DegradationReport::new()))
    }

    /// Losslessly import a strongly-typed [`UniversalModel`] from JSON.
    #[allow(clippy::type_complexity)]
    pub fn import_typed<PL, TL, PE, TE, AE>(
        &self,
        input: &str,
    ) -> Result<(UniversalModel<PL, TL, PE, TE, AE>, IdMap, DegradationReport), CodecError>
    where
        PL: for<'de> Deserialize<'de> + NodeLabel,
        TL: for<'de> Deserialize<'de> + NodeLabel,
        PE: for<'de> Deserialize<'de>,
        TE: for<'de> Deserialize<'de>,
        AE: for<'de> Deserialize<'de>,
    {
        let envelope: UnipnJsonEnvelope<PL, TL, PE, TE, AE> =
            serde_json::from_str(input).map_err(|err| CodecError::ParseError {
                format: "json",
                detail: err.to_string(),
            })?;
        if envelope.schema != UNIPN_MODEL_SCHEMA {
            return Err(CodecError::ParseError {
                format: "json",
                detail: format!(
                    "expected schema '{UNIPN_MODEL_SCHEMA}', got '{}'",
                    envelope.schema
                ),
            });
        }
        envelope
            .model
            .validate()
            .map_err(|err| CodecError::ParseError {
                format: "json",
                detail: err.to_string(),
            })?;
        let id_map = build_json_id_map(&envelope.model);
        Ok((envelope.model, id_map, DegradationReport::new()))
    }
}

fn build_json_id_map<PL, TL, PE, TE, AE>(model: &UniversalModel<PL, TL, PE, TE, AE>) -> IdMap {
    let mut id_map = IdMap::new();
    let mut used_places = BTreeSet::new();
    for place in &model.net.places {
        let ext = IdMap::sanitize_id("p", &place.name, place.id.index(), &mut used_places);
        id_map.insert_place(place.id, ext);
    }
    let mut used_transitions = BTreeSet::new();
    for transition in &model.net.transitions {
        let ext = IdMap::sanitize_id(
            "t",
            &transition.name,
            transition.id.index(),
            &mut used_transitions,
        );
        id_map.insert_transition(transition.id, ext);
    }
    id_map
}

impl ExternalCodec for JsonCodec {
    fn format_id(&self) -> &'static str {
        "json"
    }

    fn native_profiles(&self) -> UnipnProfile {
        ProfileFlag::ALL
            .iter()
            .copied()
            .fold(UnipnProfile::default(), |acc, flag| acc | flag)
    }

    fn import(
        &self,
        input: &str,
    ) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError> {
        let envelope: UnipnJsonEnvelope =
            serde_json::from_str(input).map_err(|err| CodecError::ParseError {
                format: "json",
                detail: err.to_string(),
            })?;
        if envelope.schema != UNIPN_MODEL_SCHEMA {
            return Err(CodecError::ParseError {
                format: "json",
                detail: format!(
                    "expected schema '{UNIPN_MODEL_SCHEMA}', got '{}'",
                    envelope.schema
                ),
            });
        }
        envelope
            .model
            .validate()
            .map_err(|err| CodecError::ParseError {
                format: "json",
                detail: err.to_string(),
            })?;
        let id_map = build_json_id_map(&envelope.model);
        Ok((envelope.model, id_map, DegradationReport::new()))
    }

    fn export(
        &self,
        model: &UniversalModel,
    ) -> Result<(String, IdMap, DegradationReport), CodecError> {
        model
            .validate()
            .map_err(|err| CodecError::InvalidModel {
                detail: err.to_string(),
            })?;
        let envelope = UnipnJsonEnvelope::new(model.clone());
        let text = serde_json::to_string_pretty(&envelope).map_err(|err| {
            CodecError::InvalidModel {
                detail: err.to_string(),
            }
        })?;
        let id_map = build_json_id_map(model);
        Ok((text, id_map, DegradationReport::new()))
    }
}
