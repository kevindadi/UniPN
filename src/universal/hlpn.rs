//! Colored and High-Level Data Petri Net (CPN / HLPN) payload types.
//!
//! This module extends [`UniversalNet`](super::UniversalNet) orthogonally with
//! token color sorts ([`ColorSort`]), arc/transition guards, updates, scope
//! drops, havoc sets, colored arc inscriptions, and an initial data/token store
//! ([`DataStoreSpec`]). It unifies UniPN's [`CvnNet`](crate::cvn::CvnNet) and
//! [`HlnNet`](crate::hln::HlnNet) alongside external CPN Tools and ISO/IEC
//! 15909 HLPNG representations without introducing new dependencies.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::cvn::expr::{BoolExpr, VarUpdate};
use crate::hln::{ControlToken, HlnVal};
use crate::net::PlaceId;

/// Token color sort carried by a [`UniversalPlace`](super::UniversalPlace).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ColorSort {
    /// Ordinary colorless (unit / black) tokens.
    #[default]
    Dot,
    /// Boolean tokens.
    Bool,
    /// Integer tokens with an optional finite inclusive domain `[lo, hi]`.
    Int { domain: Option<(i64, i64)> },
    /// String tokens.
    String,
    /// Finite enumeration sort.
    Enum(Vec<String>),
    /// Colored control-flow token carrying thread identity, call stack, and
    /// held-lock state (`HlnNet`).
    ThreadToken,
    /// Arbitrary external CPN / HLPNG color sort name.
    Named(String),
}

impl ColorSort {
    /// Whether this sort carries color information beyond ordinary colorless
    /// [`ColorSort::Dot`] tokens.
    pub const fn is_colored(&self) -> bool {
        !matches!(self, Self::Dot)
    }

    /// Whether domain/enumeration bounds on this color sort are valid.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Int {
                domain: Some((lo, hi)),
            } => lo <= hi,
            Self::Enum(variants) => !variants.is_empty(),
            _ => true,
        }
    }
}

/// Per-arc data and color inscription attached to a [`UniversalArc`](super::UniversalArc).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArcDataSpec {
    /// Optional three-valued guard checked on input/read arcs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<BoolExpr>,
    /// Optional simultaneous variable update performed on output arcs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<VarUpdate>,
    /// Variables removed from the store when a scope ends (`CvnArcKind::DropVars`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop_vars: Vec<String>,
    /// Variables havocked to `Unknown` when firing (`HlnArcKind::Havoc`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub havoc_vars: Vec<String>,
    /// Optional colored multiset / CPN arc expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc_expr: Option<String>,
}

impl ArcDataSpec {
    /// Create an arc inscription carrying a guard.
    pub fn guard(expr: BoolExpr) -> Self {
        Self {
            guard: Some(expr),
            ..Self::default()
        }
    }

    /// Create an arc inscription carrying a variable update.
    pub fn update(update: VarUpdate) -> Self {
        Self {
            update: Some(update),
            ..Self::default()
        }
    }

    /// Create an arc inscription dropping scoped variables.
    pub fn drop_vars(vars: Vec<String>) -> Self {
        Self {
            drop_vars: vars,
            ..Self::default()
        }
    }

    /// Create an arc inscription havocking variables to `Unknown`.
    pub fn havoc_vars(vars: Vec<String>) -> Self {
        Self {
            havoc_vars: vars,
            ..Self::default()
        }
    }

    /// Create an arc inscription carrying a colored arc expression.
    pub fn arc_expr(expr: impl Into<String>) -> Self {
        Self {
            arc_expr: Some(expr.into()),
            ..Self::default()
        }
    }

    /// Whether this inscription carries any data constraint or operation
    /// (`guard`, `update`, `drop_vars`, or `havoc_vars`).
    pub fn has_data(&self) -> bool {
        self.guard.is_some()
            || self.update.is_some()
            || !self.drop_vars.is_empty()
            || !self.havoc_vars.is_empty()
    }

    /// Whether this inscription carries a colored arc expression.
    pub fn has_color(&self) -> bool {
        self.arc_expr.is_some()
    }

    /// Whether neither data nor color fields are populated.
    pub fn is_empty(&self) -> bool {
        !self.has_data() && !self.has_color()
    }
}

/// Per-transition data specification attached to a
/// [`UniversalTransition`](super::UniversalTransition).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TransitionDataSpec {
    /// Optional structured three-valued guard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<BoolExpr>,
    /// Optional external guard expression string (CPN / Data PN).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard_expr: Option<String>,
    /// Optional structured simultaneous variable update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<VarUpdate>,
    /// Names of shared variables read by this transition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads_vars: Vec<String>,
    /// Names of shared variables written by this transition.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes_vars: Vec<String>,
}

impl TransitionDataSpec {
    /// Attach a structured guard.
    pub fn with_guard(mut self, guard: BoolExpr) -> Self {
        self.guard = Some(guard);
        self
    }

    /// Attach an external textual guard expression.
    pub fn with_guard_expr(mut self, expr: impl Into<String>) -> Self {
        self.guard_expr = Some(expr.into());
        self
    }

    /// Attach a structured variable update.
    pub fn with_update(mut self, update: VarUpdate) -> Self {
        self.update = Some(update);
        self
    }

    /// Whether no data fields are populated.
    pub fn is_empty(&self) -> bool {
        self.guard.is_none()
            && self.guard_expr.is_none()
            && self.update.is_none()
            && self.reads_vars.is_empty()
            && self.writes_vars.is_empty()
    }
}

/// Initial variable store, bounded-integer domains, and colored control
/// tokens carried by a [`UniversalModel`](super::UniversalModel).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DataStoreSpec {
    /// Initial values of named variables (`CvnExtra::vars` / `HlnState::vars`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub init_vars: BTreeMap<String, HlnVal>,
    /// Inclusive integer bounds keeping CVN/HLPN state spaces finite.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub domains: BTreeMap<String, (i64, i64)>,
    /// Initial colored control tokens per place (`HlnState::control_tokens`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub initial_tokens: BTreeMap<PlaceId, Vec<ControlToken>>,
}

impl DataStoreSpec {
    /// Create an empty data store specification.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether initial variables or integer domains are present.
    pub fn has_data(&self) -> bool {
        !self.init_vars.is_empty() || !self.domains.is_empty()
    }

    /// Whether initial colored control tokens are present.
    pub fn has_colored_tokens(&self) -> bool {
        !self.initial_tokens.is_empty()
    }

    /// Whether all fields are empty.
    pub fn is_empty(&self) -> bool {
        !self.has_data() && !self.has_colored_tokens()
    }

    /// Whether every declared integer domain satisfies `lo <= hi`.
    pub fn has_valid_domains(&self) -> bool {
        self.domains.values().all(|(lo, hi)| lo <= hi)
    }
}
