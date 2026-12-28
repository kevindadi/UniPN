//! Colored and High-Level Data Petri Net (CPN / HLPN) payload types.
//!
//! This module extends [`UniversalNet`](super::UniversalNet) orthogonally with
//! token color sorts ([`ColorSort`]), arc/transition guards, updates, scope
//! havocking sets, colored arc inscriptions, and an initial data/token store
//! ([`DataStoreSpec`]). It covers colored and data-bearing Petri nets
//! (including CPN Tools, ISO/IEC 15909 HLPNG, and Data Petri Nets) without
//! introducing external dependencies.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::expr::{BoolExpr, ConcreteVal, DataVal, Expr, VarUpdate};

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

/// Input token pattern matched on a colored/numeric arc.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TokenPattern {
    /// Bind one token value from the input place to variable `name`.
    Bind(String),
    /// Match tokens equal to an exact constant value.
    Exact(DataVal),
    /// Match any token value regardless of color (ordinary multiplicity).
    Wildcard,
}

/// Structured input/read arc inscription supporting token binding and symbolic multiplicity.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InputArcTerm {
    pub pattern: TokenPattern,
    pub multiplicity: Expr,
}

impl InputArcTerm {
    /// Match one token and bind its value to `var`.
    pub fn bind(var: impl Into<String>) -> Self {
        Self {
            pattern: TokenPattern::Bind(var.into()),
            multiplicity: Expr::const_int(1),
        }
    }

    /// Match one token equal to `value`.
    pub fn exact(value: DataVal) -> Self {
        Self {
            pattern: TokenPattern::Exact(value),
            multiplicity: Expr::const_int(1),
        }
    }

    /// Match `mult` tokens of any color.
    pub fn wildcard(mult: Expr) -> Self {
        Self {
            pattern: TokenPattern::Wildcard,
            multiplicity: mult,
        }
    }

    /// Whether this term references a symbolic parameter.
    pub fn has_params(&self) -> bool {
        self.multiplicity.has_params()
    }
}

/// Structured output arc inscription producing computed token values with multiplicity.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TokenOutputTerm {
    pub value: Expr,
    pub multiplicity: Expr,
}

impl TokenOutputTerm {
    /// Produce one token evaluated from `value`.
    pub fn single(value: Expr) -> Self {
        Self {
            value,
            multiplicity: Expr::const_int(1),
        }
    }

    /// Produce `mult` colorless unit tokens.
    pub fn unit_multiplicity(mult: Expr) -> Self {
        Self {
            value: Expr::Lit(super::expr::Val::Concrete(ConcreteVal::Unit)),
            multiplicity: mult,
        }
    }

    /// Whether this term produces a colored (non-unit) token value.
    pub fn is_colored(&self) -> bool {
        !matches!(self.value, Expr::Lit(super::expr::Val::Concrete(ConcreteVal::Unit)))
    }

    /// Whether this term references a symbolic parameter.
    pub fn has_params(&self) -> bool {
        self.value.has_params() || self.multiplicity.has_params()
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
    /// Variables removed from the store when a scope ends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drop_vars: Vec<String>,
    /// Variables havocked to `Unknown` when firing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub havoc_vars: Vec<String>,
    /// Optional opaque colored multiset / CPN arc expression text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc_expr: Option<String>,
    /// Structured input/read token binding and multiplicity terms.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_patterns: Vec<InputArcTerm>,
    /// Structured output token value and multiplicity terms.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub output_terms: Vec<TokenOutputTerm>,
}

// Extracts variables from structured AST fields (`guard`, `update`,
// `input_patterns`, `output_terms`, `drop_vars`, `havoc_vars`). Opaque text in
// `arc_expr` is not parsed and must be declared via transition
// `reads_vars`/`writes_vars`.
impl crate::net::VariableAccess<String> for ArcDataSpec {
    fn read_vars(&self) -> Vec<String> {
        let mut vars = std::collections::BTreeSet::new();
        if let Some(guard) = &self.guard {
            guard.collect_vars(&mut vars);
        }
        if let Some(update) = &self.update {
            for expr in update.values() {
                expr.collect_vars(&mut vars);
            }
        }
        for term in &self.input_patterns {
            term.multiplicity.collect_vars(&mut vars);
        }
        for term in &self.output_terms {
            term.value.collect_vars(&mut vars);
            term.multiplicity.collect_vars(&mut vars);
        }
        vars.into_iter().collect()
    }

    fn write_vars(&self) -> Vec<String> {
        let mut vars = std::collections::BTreeSet::new();
        vars.extend(self.drop_vars.iter().cloned());
        vars.extend(self.havoc_vars.iter().cloned());
        if let Some(update) = &self.update {
            vars.extend(update.keys().cloned());
        }
        vars.into_iter().collect()
    }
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

    /// Whether this inscription carries any colored arc expression or token pattern/value.
    pub fn has_color(&self) -> bool {
        self.arc_expr.is_some()
            || self
                .input_patterns
                .iter()
                .any(|t| !matches!(t.pattern, TokenPattern::Wildcard))
            || self.output_terms.iter().any(TokenOutputTerm::is_colored)
    }

    /// Whether any embedded expression references a symbolic [`Expr::Param`].
    pub fn has_params(&self) -> bool {
        self.guard.as_ref().is_some_and(BoolExpr::has_params)
            || self
                .update
                .as_ref()
                .is_some_and(|u| u.values().any(Expr::has_params))
            || self.input_patterns.iter().any(InputArcTerm::has_params)
            || self.output_terms.iter().any(TokenOutputTerm::has_params)
    }

    /// Whether no data, color, or structured term fields are populated.
    pub fn is_empty(&self) -> bool {
        !self.has_data()
            && !self.has_color()
            && self.input_patterns.is_empty()
            && self.output_terms.is_empty()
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

    /// Whether any embedded guard or update references a symbolic [`Expr::Param`].
    pub fn has_params(&self) -> bool {
        self.guard.as_ref().is_some_and(BoolExpr::has_params)
            || self
                .update
                .as_ref()
                .is_some_and(|u| u.values().any(Expr::has_params))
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

/// Initial variable store and bounded-integer domains carried by a
/// [`UniversalModel`](super::UniversalModel). Initial tokens (ordinary counts,
/// typed multisets, or symbolic expressions) live directly in
/// `UniversalModel::initial: Marking<TokenInit>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DataStoreSpec {
    /// Initial values of named variables.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub init_vars: BTreeMap<String, DataVal>,
    /// Inclusive integer bounds keeping variable state spaces finite.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub domains: BTreeMap<String, (i64, i64)>,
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

    /// Whether all fields are empty.
    pub fn is_empty(&self) -> bool {
        !self.has_data()
    }

    /// Whether every declared integer domain satisfies `lo <= hi`.
    pub fn has_valid_domains(&self) -> bool {
        self.domains.values().all(|(lo, hi)| lo <= hi)
    }
}
