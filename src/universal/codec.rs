//! External format codec trait, bidirectional [`IdMap`], and [`CodecError`].
//!
//! External Petri-net tools impose format-specific identifier rules and
//! semantic subsets. Every [`ExternalCodec`] implementation returns both a
//! bidirectional [`IdMap`] (for mapping tool counterexamples back to UniPN
//! node IDs and source spans) and an explicit [`DegradationReport`] recording
//! every lost feature.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::net::{NodeLabel, PlaceId, TransitionId};

use super::lpn::UniversalModel;
use super::profile::{DegradationReport, UnipnProfile};

/// Schema identifier carried by [`UnipnJsonEnvelope`].
pub const UNIPN_MODEL_SCHEMA: &str = "unipn-model/3";

/// Schema identifier carried by [`UnipnReportEnvelope`].
pub const UNIPN_REPORT_SCHEMA: &str = "unipn-report/1";

/// Versioned JSON interchange envelope wrapping a [`UniversalModel<PL, TL, PE, TE, AE>`].
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "PL: Serialize, TL: Serialize, PE: Serialize, TE: Serialize, AE: Serialize",
    deserialize = "PL: Deserialize<'de>, TL: Deserialize<'de>, PE: Deserialize<'de>, TE: Deserialize<'de>, AE: Deserialize<'de>",
))]
pub struct UnipnJsonEnvelope<PL = String, TL = String, PE = (), TE = (), AE = ()> {
    pub schema: String,
    pub model: UniversalModel<PL, TL, PE, TE, AE>,
}

impl<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone> Clone
    for UnipnJsonEnvelope<PL, TL, PE, TE, AE>
{
    fn clone(&self) -> Self {
        Self {
            schema: self.schema.clone(),
            model: self.model.clone(),
        }
    }
}

impl<PL: fmt::Debug, TL: fmt::Debug, PE: fmt::Debug, TE: fmt::Debug, AE: fmt::Debug> fmt::Debug
    for UnipnJsonEnvelope<PL, TL, PE, TE, AE>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnipnJsonEnvelope")
            .field("schema", &self.schema)
            .field("model", &self.model)
            .finish()
    }
}

impl<PL: PartialEq, TL: PartialEq, PE: PartialEq, TE: PartialEq, AE: PartialEq> PartialEq
    for UnipnJsonEnvelope<PL, TL, PE, TE, AE>
{
    fn eq(&self, other: &Self) -> bool {
        self.schema == other.schema && self.model == other.model
    }
}

impl<PL, TL, PE, TE, AE> UnipnJsonEnvelope<PL, TL, PE, TE, AE> {
    /// Wrap `model` with [`UNIPN_MODEL_SCHEMA`].
    pub fn new(model: UniversalModel<PL, TL, PE, TE, AE>) -> Self {
        Self {
            schema: UNIPN_MODEL_SCHEMA.to_string(),
            model,
        }
    }
}

/// Versioned JSON envelope wrapping any serializable analysis report payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnipnReportEnvelope<T> {
    pub schema: String,
    pub kind: String,
    pub payload: T,
}

impl<T> UnipnReportEnvelope<T> {
    /// Wrap `payload` with [`UNIPN_REPORT_SCHEMA`] and a caller-chosen `kind` label.
    pub fn new(kind: impl Into<String>, payload: T) -> Self {
        Self {
            schema: UNIPN_REPORT_SCHEMA.to_string(),
            kind: kind.into(),
            payload,
        }
    }
}

/// Bidirectional mapping between UniPN node IDs and external format identifiers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdMap {
    pub place_to_ext: BTreeMap<PlaceId, String>,
    pub ext_to_place: BTreeMap<String, PlaceId>,
    pub transition_to_ext: BTreeMap<TransitionId, String>,
    pub ext_to_transition: BTreeMap<String, TransitionId>,
}

impl IdMap {
    /// Create an empty bidirectional mapping.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a place ID mapping in both directions.
    pub fn insert_place(&mut self, id: PlaceId, ext: impl Into<String>) {
        let ext = ext.into();
        self.place_to_ext.insert(id, ext.clone());
        self.ext_to_place.insert(ext, id);
    }

    /// Record a transition ID mapping in both directions.
    pub fn insert_transition(&mut self, id: TransitionId, ext: impl Into<String>) {
        let ext = ext.into();
        self.transition_to_ext.insert(id, ext.clone());
        self.ext_to_transition.insert(ext, id);
    }

    /// Look up the external identifier assigned to `id`.
    pub fn place_ext(&self, id: PlaceId) -> Option<&str> {
        self.place_to_ext.get(&id).map(String::as_str)
    }

    /// Look up the UniPN [`PlaceId`] assigned to external identifier `ext`.
    pub fn place_id(&self, ext: &str) -> Option<PlaceId> {
        self.ext_to_place.get(ext).copied()
    }

    /// Look up the external identifier assigned to `id`.
    pub fn transition_ext(&self, id: TransitionId) -> Option<&str> {
        self.transition_to_ext.get(&id).map(String::as_str)
    }

    /// Look up the UniPN [`TransitionId`] assigned to external identifier `ext`.
    pub fn transition_id(&self, ext: &str) -> Option<TransitionId> {
        self.ext_to_transition.get(ext).copied()
    }

    /// Produce a deterministic, collision-free ASCII identifier matching
    /// `[A-Za-z_][A-Za-z0-9_]*` and register it in `used`.
    pub fn sanitize_id(
        prefix: &str,
        raw: &str,
        index: usize,
        used: &mut BTreeSet<String>,
    ) -> String {
        let mut base = String::with_capacity(raw.len() + prefix.len());
        for ch in raw.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                base.push(ch);
            } else {
                base.push('_');
            }
        }
        if base.is_empty() {
            base = format!("{prefix}{index}");
        } else if base.as_bytes()[0].is_ascii_digit() {
            base = format!("{prefix}_{base}");
        }

        if used.insert(base.clone()) {
            return base;
        }
        let mut suffix = 1usize;
        loop {
            let candidate = format!("{base}_{suffix}");
            if used.insert(candidate.clone()) {
                return candidate;
            }
            suffix += 1;
        }
    }
}

/// Failure returned by [`ExternalCodec::import`] and [`ExternalCodec::export`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// This codec does not support importing models.
    UnsupportedImport { format: &'static str },
    /// This codec does not support exporting models.
    UnsupportedExport { format: &'static str },
    /// Input text could not be parsed in the target format.
    ParseError { format: &'static str, detail: String },
    /// Input model contains invalid structure or parameters for export.
    InvalidModel { detail: String },
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedImport { format } => {
                write!(f, "import is not supported for format '{format}'")
            }
            Self::UnsupportedExport { format } => {
                write!(f, "export is not supported for format '{format}'")
            }
            Self::ParseError { format, detail } => {
                write!(f, "failed to parse '{format}': {detail}")
            }
            Self::InvalidModel { detail } => write!(f, "invalid model: {detail}"),
        }
    }
}

impl std::error::Error for CodecError {}

/// Format codec bridging [`UniversalModel`] and external Petri-net tool files.
pub trait ExternalCodec {
    /// Canonical lowercase format identifier (e.g. `"pnml"`, `"tina"`, `"lola"`,
    /// `"romeo"`, `"tapaal"`, `"oris"`).
    fn format_id(&self) -> &'static str;

    /// Profile flags natively preserved by this external format.
    fn native_profiles(&self) -> UnipnProfile;

    /// Parse an external model string into a [`UniversalModel`], its [`IdMap`],
    /// and any explicit [`DegradationReport`].
    fn import(&self, input: &str) -> Result<(UniversalModel, IdMap, DegradationReport), CodecError>;

    /// Serialize a [`UniversalModel`] into the external format, returning the
    /// encoded text, the generated [`IdMap`], and any explicit
    /// [`DegradationReport`].
    fn export(&self, model: &UniversalModel) -> Result<(String, IdMap, DegradationReport), CodecError>;

    /// Serialize a custom-labeled/extended [`UniversalModel<PL, TL, PE, TE, AE>`].
    /// Defaults to projecting labels via [`UniversalModel::erase_labels`];
    /// codecs such as `JsonCodec` can preserve typed payloads directly.
    fn export_labeled<PL: NodeLabel, TL: NodeLabel, PE, TE, AE>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
    ) -> Result<(String, IdMap, DegradationReport), CodecError>
    where
        Self: Sized,
    {
        self.export(&model.erase_labels())
    }
}
