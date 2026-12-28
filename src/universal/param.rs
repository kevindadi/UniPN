//! Unified initial token representation ([`TokenInit`]), symbolic parameter
//! specifications ([`ParamSpec`]), and concrete instantiation
//! ([`UniversalModel::instantiate`]).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::net::{ArcDir, Marking, PlaceId, PlaceTokens, TokenBag};

use super::expr::{ConcreteVal, DataVal, Expr, GuardResult, Val, eval_expr_with_params, eval_guard_with_params};
use super::hlpn::{ColorSort, TokenPattern};
use super::lpn::{NodeLabel, UniversalModel, UniversalNet};
use super::profile::ProfileFlag;
use super::validate::ValidationError;

/// Unified initial token slot stored inside `UniversalModel::initial`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TokenInit {
    /// Ordinary colorless black-dot token count.
    Count(usize),
    /// Concrete typed/numeric multiset of tokens.
    Bag(TokenBag<DataVal>),
    /// Symbolic parameter expression evaluating to a non-negative token count.
    Symbolic(Expr),
}

impl Default for TokenInit {
    fn default() -> Self {
        Self::Count(0)
    }
}

impl PlaceTokens for TokenInit {
    fn is_empty_place(&self) -> bool {
        match self {
            Self::Count(n) => *n == 0,
            Self::Bag(bag) => bag.is_empty(),
            Self::Symbolic(_) => false,
        }
    }

    fn token_count(&self) -> Option<usize> {
        match self {
            Self::Count(n) => Some(*n),
            Self::Bag(bag) => Some(bag.total_count()),
            Self::Symbolic(_) => None,
        }
    }
}

impl TokenInit {
    /// Whether this slot carries typed tokens distinct from [`DataVal::Unit`].
    pub fn has_colored_tokens(&self) -> bool {
        match self {
            Self::Bag(bag) => bag.distinct_values().any(|v| *v != DataVal::Unit),
            Self::Count(_) | Self::Symbolic(_) => false,
        }
    }

    /// Whether this slot contains a symbolic parameter expression.
    pub fn has_params(&self) -> bool {
        matches!(self, Self::Symbolic(_))
    }

    /// Convert a concrete token slot into a [`TokenBag<DataVal>`] (`None` if symbolic).
    pub fn to_token_bag(&self) -> Option<TokenBag<DataVal>> {
        match self {
            Self::Count(n) => {
                let mut bag = TokenBag::new();
                bag.insert(DataVal::Unit, *n);
                Some(bag)
            }
            Self::Bag(bag) => Some(bag.clone()),
            Self::Symbolic(_) => None,
        }
    }
}

impl Marking<TokenInit> {
    /// Convenience accessor returning the discrete token count (`0` for symbolic or out-of-range).
    pub fn tokens(&self, place: PlaceId) -> usize {
        self.get(place)
            .and_then(PlaceTokens::token_count)
            .unwrap_or(0)
    }

    /// Convert every concrete place slot into a [`TokenBag<DataVal>`] (`None` if any is symbolic).
    pub fn to_token_bag_marking(&self) -> Option<Marking<TokenBag<DataVal>>> {
        let bags = self
            .0
            .iter()
            .map(TokenInit::to_token_bag)
            .collect::<Option<Vec<TokenBag<DataVal>>>>()?;
        Some(Marking::new(bags))
    }
}

impl From<Marking<usize>> for Marking<TokenInit> {
    fn from(marking: Marking<usize>) -> Self {
        Self::new(marking.0.into_iter().map(TokenInit::Count).collect())
    }
}

impl From<Marking<TokenBag<DataVal>>> for Marking<TokenInit> {
    fn from(marking: Marking<TokenBag<DataVal>>) -> Self {
        Self::new(marking.0.into_iter().map(TokenInit::Bag).collect())
    }
}

/// Check whether a concrete [`DataVal`] conforms to a [`ColorSort`].
pub fn value_matches_sort(val: &DataVal, sort: &ColorSort) -> bool {
    match sort {
        ColorSort::Dot => matches!(val, DataVal::Unit),
        ColorSort::Bool => matches!(val, DataVal::Bool(_)),
        ColorSort::Int { domain } => match val {
            DataVal::Int(n) => domain.is_none_or(|(lo, hi)| *n >= lo && *n <= hi),
            _ => false,
        },
        ColorSort::String => matches!(val, DataVal::Str(_)),
        ColorSort::Enum(variants) => matches!(val, DataVal::Enum(s) if variants.iter().any(|v| v == s)),
        ColorSort::Named(_) => true,
    }
}

/// Declaration of one symbolic parameter in a [`ParamSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParamDecl {
    pub name: String,
    pub sort: ColorSort,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<DataVal>,
}

/// Symbolic parameter declarations, domain constraints, and symbolic place capacities.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParamSpec {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, ParamDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<super::expr::BoolExpr>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub symbolic_capacities: BTreeMap<PlaceId, Expr>,
}

impl ParamSpec {
    /// Create an empty parameter specification.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether no parameters, constraints, or symbolic capacities are declared.
    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
            && self.constraints.is_empty()
            && self.symbolic_capacities.is_empty()
    }

    /// Declare a symbolic parameter with its sort and optional default value.
    pub fn declare(
        &mut self,
        name: impl Into<String>,
        sort: ColorSort,
        default_value: Option<DataVal>,
    ) {
        let name = name.into();
        self.params.insert(
            name.clone(),
            ParamDecl {
                name,
                sort,
                default_value,
            },
        );
    }

    /// Append a constraint guard over declared parameters.
    pub fn add_constraint(&mut self, constraint: super::expr::BoolExpr) {
        self.constraints.push(constraint);
    }
}

/// Failure returned by [`UniversalModel::instantiate`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstantiationError {
    MissingParameter { name: String },
    TypeOrDomainMismatch { name: String, detail: String },
    ConstraintViolated { index: usize },
    InvalidEvaluatedCount { place: PlaceId, detail: String },
    InvalidEvaluatedCapacity { place: PlaceId, detail: String },
    InvalidEvaluatedInterval { transition: crate::net::TransitionId, detail: String },
    InvalidEvaluatedWeight { arc_index: usize, detail: String },
    ValidationFailed(ValidationError),
}

impl fmt::Display for InstantiationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingParameter { name } => write!(f, "missing required parameter '{name}'"),
            Self::TypeOrDomainMismatch { name, detail } => {
                write!(f, "parameter '{name}' violates sort/domain: {detail}")
            }
            Self::ConstraintViolated { index } => {
                write!(f, "parameter constraint {index} was not satisfied")
            }
            Self::InvalidEvaluatedCount { place, detail } => {
                write!(f, "symbolic marking at place {} failed: {detail}", place.index())
            }
            Self::InvalidEvaluatedCapacity { place, detail } => {
                write!(f, "symbolic capacity at place {} failed: {detail}", place.index())
            }
            Self::InvalidEvaluatedInterval { transition, detail } => {
                write!(
                    f,
                    "symbolic timing interval at transition {} failed: {detail}",
                    transition.index()
                )
            }
            Self::InvalidEvaluatedWeight { arc_index, detail } => {
                write!(f, "symbolic arc weight at arc {arc_index} failed: {detail}")
            }
            Self::ValidationFailed(err) => write!(f, "instantiated model invalid: {err}"),
        }
    }
}

impl std::error::Error for InstantiationError {}

fn eval_non_neg_usize(expr: &Expr, params: &BTreeMap<String, Val>) -> Result<usize, String> {
    let vars = BTreeMap::new();
    match eval_expr_with_params(expr, &vars, params) {
        Val::Concrete(ConcreteVal::Int(n)) if n >= 0 => {
            usize::try_from(n).map_err(|_| format!("value {n} overflows usize"))
        }
        other => Err(format!("expected non-negative integer, got {other}")),
    }
}

impl<PL: Clone + NodeLabel, TL: Clone + NodeLabel> UniversalModel<PL, TL> {
    /// Instantiate all symbolic parameters in `self` with `valuation`, validating
    /// parameter sorts, domain bounds, constraints, evaluated markings, capacities,
    /// intervals, and arc weights, and clearing `ProfileFlag::Parametric`.
    pub fn instantiate(
        &self,
        valuation: &BTreeMap<String, DataVal>,
    ) -> Result<UniversalModel<PL, TL>, InstantiationError> {
        let mut scalar_params: BTreeMap<String, Val> = BTreeMap::new();
        let mut concrete_params: BTreeMap<String, ConcreteVal> = BTreeMap::new();

        for (name, decl) in &self.param_spec.params {
            let value = valuation
                .get(name)
                .or(decl.default_value.as_ref())
                .ok_or_else(|| InstantiationError::MissingParameter { name: name.clone() })?;
            if !decl.sort.is_valid() {
                return Err(InstantiationError::TypeOrDomainMismatch {
                    name: name.clone(),
                    detail: "declared parameter sort is invalid".to_string(),
                });
            }
            if !value_matches_sort(value, &decl.sort) {
                return Err(InstantiationError::TypeOrDomainMismatch {
                    name: name.clone(),
                    detail: format!("value {value} does not match {:?}", decl.sort),
                });
            }
            let scalar = value.to_scalar_val();
            if let Val::Concrete(c) = &scalar {
                concrete_params.insert(name.clone(), c.clone());
            }
            scalar_params.insert(name.clone(), scalar);
        }

        // Allow callers to pass extra parameters referenced directly without a decl.
        for (name, value) in valuation {
            if !scalar_params.contains_key(name) {
                let scalar = value.to_scalar_val();
                if let Val::Concrete(c) = &scalar {
                    concrete_params.insert(name.clone(), c.clone());
                }
                scalar_params.insert(name.clone(), scalar);
            }
        }

        let empty_vars = BTreeMap::new();
        for (index, constraint) in self.param_spec.constraints.iter().enumerate() {
            if eval_guard_with_params(constraint, &empty_vars, &scalar_params) != GuardResult::True {
                return Err(InstantiationError::ConstraintViolated { index });
            }
        }

        let mut out = self.clone();

        // 1. Instantiate symbolic initial token slots.
        for (idx, slot) in out.initial.0.iter_mut().enumerate() {
            if let TokenInit::Symbolic(expr) = slot {
                let count = eval_non_neg_usize(expr, &scalar_params).map_err(|detail| {
                    InstantiationError::InvalidEvaluatedCount {
                        place: PlaceId(idx),
                        detail,
                    }
                })?;
                *slot = TokenInit::Count(count);
            }
        }

        // 2. Instantiate symbolic capacities.
        for (&place, expr) in &self.param_spec.symbolic_capacities {
            let cap = eval_non_neg_usize(expr, &scalar_params).map_err(|detail| {
                InstantiationError::InvalidEvaluatedCapacity { place, detail }
            })?;
            let Some(p) = out.net.places.get_mut(place.index()) else {
                return Err(InstantiationError::InvalidEvaluatedCapacity {
                    place,
                    detail: "place id out of range".to_string(),
                });
            };
            p.kind.capacity = Some(cap);
        }

        // 3. Instantiate transition parametric intervals, guards, and updates.
        for transition in &mut out.net.transitions {
            if let Some(timing) = &mut transition.kind.timing
                && let Some(pi) = timing.param_interval.take()
            {
                let iv = pi.instantiate(&scalar_params).map_err(|detail| {
                    InstantiationError::InvalidEvaluatedInterval {
                        transition: transition.id,
                        detail,
                    }
                })?;
                timing.interval = iv;
            }
            if let Some(data) = &mut transition.kind.data {
                if let Some(guard) = &mut data.guard {
                    *guard = guard.substitute_params(&concrete_params);
                }
                if let Some(update) = &mut data.update {
                    for expr in update.values_mut() {
                        *expr = expr.substitute_params(&concrete_params);
                    }
                }
            }
        }

        // 4. Instantiate arc guards, updates, input_patterns, and output_terms.
        let (places, transitions, mut arcs) = out.net.into_parts();
        for (arc_index, arc) in arcs.iter_mut().enumerate() {
            if let Some(spec) = &mut arc.kind.data {
                if let Some(guard) = &mut spec.guard {
                    *guard = guard.substitute_params(&concrete_params);
                }
                if let Some(update) = &mut spec.update {
                    for expr in update.values_mut() {
                        *expr = expr.substitute_params(&concrete_params);
                    }
                }
                let simple_dir = !matches!(arc.direction, ArcDir::Reset | ArcDir::Broadcast { .. });
                let mut fold_in_weight: Option<usize> = None;
                let mut all_in_foldable = true;
                let mut any_in_had_params = false;
                let mut in_terms = Vec::with_capacity(spec.input_patterns.len());
                for mut term in spec.input_patterns.drain(..) {
                    any_in_had_params |= term.has_params();
                    term.multiplicity = term.multiplicity.substitute_params(&concrete_params);
                    if let Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) = term.multiplicity
                        && n <= 0
                    {
                        return Err(InstantiationError::InvalidEvaluatedWeight {
                            arc_index,
                            detail: format!("multiplicity must be > 0, got {n}"),
                        });
                    }
                    let foldable = matches!(
                        &term.pattern,
                        TokenPattern::Wildcard | TokenPattern::Exact(DataVal::Unit)
                    ) && matches!(
                        term.multiplicity,
                        Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) if n > 0
                    );
                    if foldable {
                        if let Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) = term.multiplicity {
                            let w = usize::try_from(n).map_err(|_| {
                                InstantiationError::InvalidEvaluatedWeight {
                                    arc_index,
                                    detail: format!("weight {n} overflows usize"),
                                }
                            })?;
                            fold_in_weight =
                                Some(fold_in_weight.map_or(w, |prev| prev.saturating_add(w)));
                        }
                    } else {
                        all_in_foldable = false;
                    }
                    in_terms.push(term);
                }

                let mut fold_out_weight: Option<usize> = None;
                let mut all_out_foldable = true;
                let mut any_out_had_params = false;
                let mut out_terms = Vec::with_capacity(spec.output_terms.len());
                for mut term in spec.output_terms.drain(..) {
                    any_out_had_params |= term.has_params();
                    term.value = term.value.substitute_params(&concrete_params);
                    term.multiplicity = term.multiplicity.substitute_params(&concrete_params);
                    if let Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) = term.multiplicity
                        && n <= 0
                    {
                        return Err(InstantiationError::InvalidEvaluatedWeight {
                            arc_index,
                            detail: format!("multiplicity must be > 0, got {n}"),
                        });
                    }
                    let foldable = !term.is_colored()
                        && matches!(
                            term.multiplicity,
                            Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) if n > 0
                        );
                    if foldable {
                        if let Expr::Lit(Val::Concrete(ConcreteVal::Int(n))) = term.multiplicity {
                            let w = usize::try_from(n).map_err(|_| {
                                InstantiationError::InvalidEvaluatedWeight {
                                    arc_index,
                                    detail: format!("weight {n} overflows usize"),
                                }
                            })?;
                            fold_out_weight =
                                Some(fold_out_weight.map_or(w, |prev| prev.saturating_add(w)));
                        }
                    } else {
                        all_out_foldable = false;
                    }
                    out_terms.push(term);
                }

                // Only fold into `arc.weight` when EVERY term on the arc side collapses
                // cleanly, so no sibling term can ever shadow the folded weight.
                let mut folded_weight = None;
                if simple_dir && any_in_had_params && all_in_foldable && !in_terms.is_empty() {
                    folded_weight = fold_in_weight;
                    spec.input_patterns.clear();
                } else {
                    spec.input_patterns = in_terms;
                }
                if simple_dir && any_out_had_params && all_out_foldable && !out_terms.is_empty() {
                    folded_weight = fold_out_weight;
                    spec.output_terms.clear();
                } else {
                    spec.output_terms = out_terms;
                }

                if let Some(w) = folded_weight {
                    arc.weight = w;
                }
                if spec.is_empty() {
                    arc.kind.data = None;
                }
            }
        }
        out.net = UniversalNet::from_parts(places, transitions, arcs);

        // Reject any remaining unbound `Expr::Param` anywhere in the instantiated model.
        let mut unbound = std::collections::BTreeSet::new();
        for tr in &out.net.transitions {
            if let Some(data) = &tr.kind.data {
                if let Some(g) = &data.guard {
                    g.collect_params(&mut unbound);
                }
                if let Some(u) = &data.update {
                    for expr in u.values() {
                        expr.collect_params(&mut unbound);
                    }
                }
            }
        }
        for arc in out.net.arcs() {
            if let Some(data) = &arc.kind.data {
                if let Some(g) = &data.guard {
                    g.collect_params(&mut unbound);
                }
                if let Some(u) = &data.update {
                    for expr in u.values() {
                        expr.collect_params(&mut unbound);
                    }
                }
                for term in &data.input_patterns {
                    term.multiplicity.collect_params(&mut unbound);
                }
                for term in &data.output_terms {
                    term.value.collect_params(&mut unbound);
                    term.multiplicity.collect_params(&mut unbound);
                }
            }
        }
        if let Some(name) = unbound.into_iter().next() {
            return Err(InstantiationError::MissingParameter { name });
        }

        out.param_spec = ParamSpec::new();
        out.profiles.remove(ProfileFlag::Parametric);
        out.profiles |= Self::infer_profile_with_store(
            &out.net,
            &out.initial,
            &out.data_store,
            &out.param_spec,
        );

        out.validate()
            .map_err(InstantiationError::ValidationFailed)?;
        Ok(out)
    }
}
