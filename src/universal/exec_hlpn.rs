//! Unified higher-order execution engine supporting ordinary P/T nets,
//! Data Petri Nets (DPN), and numeric/colored token Petri nets (CPN) over one
//! [`UniversalModel`] without frontend-specific wrapper types.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::analysis::{
    ActionTransition, AnalysisConfig, ReachabilityGraph, TransitionSystem, explore_ts,
    find_deadlocks,
};
use crate::net::{ArcDir, Marking, PlaceId, TokenBag, TransitionId};

use super::backend::{BackendResult, BackendTraceStep, BackendVerdict, PnBackend, QuerySpec};
use super::expr::{ConcreteVal, DataVal, Expr, Val, eval_expr, eval_guard};
use super::hlpn::TokenPattern;
use super::lpn::{CapacityPolicy, UniversalModel};
use super::param::{TokenInit, value_matches_sort};
use super::profile::{ApproximationKind, DegradationReport, ProfileFlag, UnipnProfile};
use super::validate::ValidationError;

/// One fired transition paired with its concrete variable binding (empty for
/// uncolored P/T and DPN steps).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FiredMode {
    pub transition: TransitionId,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub binding: BTreeMap<String, DataVal>,
}

impl ActionTransition for FiredMode {
    fn transition_id(&self) -> TransitionId {
        self.transition
    }
}

/// Runtime state of a [`HigherOrderNetView`]: a canonical multiset marking
/// plus the named data variable store.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HigherOrderState {
    pub marking: Marking<TokenBag<DataVal>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub vars: BTreeMap<String, DataVal>,
}

impl HigherOrderState {
    /// Construct the initial execution state from a concrete [`UniversalModel`].
    pub fn from_model(model: &UniversalModel) -> Result<Self, HigherOrderError> {
        let marking = model
            .initial
            .to_token_bag_marking()
            .ok_or(HigherOrderError::UninstantiatedParameters)?;
        Ok(Self {
            marking,
            vars: model.data_store.init_vars.clone(),
        })
    }

    /// Project the multiset marking down to discrete token counts per place.
    pub fn count_marking(&self) -> Marking<usize> {
        let counts = self
            .marking
            .0
            .iter()
            .map(TokenBag::total_count)
            .collect();
        Marking::new(counts)
    }
}

impl AsRef<Marking<TokenBag<DataVal>>> for HigherOrderState {
    fn as_ref(&self) -> &Marking<TokenBag<DataVal>> {
        &self.marking
    }
}

/// How [`HigherOrderNetView`] handles an integer variable update outside its
/// declared `[lo, hi]` domain in `data_store.domains`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DomainOverflowPolicy {
    /// Reject the transition firing when the updated value leaves `[lo, hi]`.
    #[default]
    Reject,
    /// Clamp the updated value to `[lo, hi]`.
    Clamp,
    /// Widen the updated value to [`DataVal::Unknown`].
    Unknown,
}

/// Execution configuration for [`HigherOrderNetView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HigherOrderConfig {
    /// Enforce static transition preemption priorities.
    pub enforce_priority: bool,
    /// Policy applied when a variable update exits its declared domain.
    pub domain_policy: DomainOverflowPolicy,
    /// Safety cap on distinct bindings enumerated per transition per state.
    pub max_bindings_per_transition: usize,
}

impl Default for HigherOrderConfig {
    fn default() -> Self {
        Self {
            enforce_priority: false,
            domain_policy: DomainOverflowPolicy::Reject,
            max_bindings_per_transition: 1024,
        }
    }
}

/// Error returned when constructing or initializing a [`HigherOrderNetView`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HigherOrderError {
    /// The model still contains uninstantiated symbolic parameters.
    UninstantiatedParameters,
    /// The model carries opaque textual guard/arc expressions without structured ASTs.
    OpaqueExpression { detail: String },
    /// Structural or parameter validation failed.
    InvalidModel(ValidationError),
}

impl fmt::Display for HigherOrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UninstantiatedParameters => {
                write!(f, "model contains uninstantiated symbolic parameters")
            }
            Self::OpaqueExpression { detail } => {
                write!(f, "cannot execute opaque expression: {detail}")
            }
            Self::InvalidModel(err) => write!(f, "invalid model: {err}"),
        }
    }
}

impl std::error::Error for HigherOrderError {}

/// Action-generic execution view over [`UniversalModel`] supporting P/T, DPN,
/// and numeric/colored-token CPN semantics natively.
pub struct HigherOrderNetView<'a> {
    model: &'a UniversalModel,
    config: HigherOrderConfig,
}

impl<'a> HigherOrderNetView<'a> {
    /// Validate `model` and construct an executable higher-order view.
    pub fn new(
        model: &'a UniversalModel,
        config: HigherOrderConfig,
    ) -> Result<Self, HigherOrderError> {
        model.validate().map_err(HigherOrderError::InvalidModel)?;
        if model.profiles.contains(ProfileFlag::Parametric)
            || !model.param_spec.is_empty()
            || model.initial.0.iter().any(TokenInit::has_params)
        {
            return Err(HigherOrderError::UninstantiatedParameters);
        }
        for tr in &model.net.transitions {
            if let Some(timing) = &tr.kind.timing
                && timing.param_interval.as_ref().is_some_and(|pi| pi.has_params())
            {
                return Err(HigherOrderError::UninstantiatedParameters);
            }
            if let Some(data) = &tr.kind.data {
                if data.has_params() {
                    return Err(HigherOrderError::UninstantiatedParameters);
                }
                if data.guard.is_none() && data.guard_expr.is_some() {
                    return Err(HigherOrderError::OpaqueExpression {
                        detail: format!(
                            "transition '{}' has opaque guard_expr without structured guard",
                            tr.name
                        ),
                    });
                }
            }
        }
        for (idx, arc) in model.net.arcs().iter().enumerate() {
            if let Some(data) = &arc.kind.data {
                if data.has_params() {
                    return Err(HigherOrderError::UninstantiatedParameters);
                }
                if data.arc_expr.is_some()
                    && data.input_patterns.is_empty()
                    && data.output_terms.is_empty()
                {
                    return Err(HigherOrderError::OpaqueExpression {
                        detail: format!(
                            "arc {idx} has opaque arc_expr without structured input_patterns/output_terms"
                        ),
                    });
                }
            }
        }
        Ok(Self { model, config })
    }

    fn overlay_env(
        vars: &BTreeMap<String, DataVal>,
        binding: &BTreeMap<String, DataVal>,
    ) -> BTreeMap<String, Val> {
        let mut env = BTreeMap::new();
        for (k, v) in vars {
            env.insert(k.clone(), v.to_scalar_val());
        }
        for (k, v) in binding {
            env.insert(k.clone(), v.to_scalar_val());
        }
        env
    }

    fn eval_mult(expr: &Expr, env: &BTreeMap<String, Val>) -> Option<usize> {
        match eval_expr(expr, env) {
            Val::Concrete(ConcreteVal::Int(n)) if n > 0 => usize::try_from(n).ok(),
            _ => None,
        }
    }

    fn guards_allow(
        &self,
        transition: TransitionId,
        vars: &BTreeMap<String, DataVal>,
        binding: &BTreeMap<String, DataVal>,
    ) -> bool {
        let env = Self::overlay_env(vars, binding);
        if let Some(tr) = self.model.net.transition(transition)
            && let Some(data) = &tr.kind.data
            && let Some(guard) = &data.guard
            && !eval_guard(guard, &env).is_not_false()
        {
            return false;
        }
        for arc in self.model.net.arcs_for(transition) {
            if let Some(data) = &arc.kind.data
                && let Some(guard) = &data.guard
                && !eval_guard(guard, &env).is_not_false()
            {
                return false;
            }
        }
        true
    }

    fn check_inhibitors(&self, marking: &Marking<TokenBag<DataVal>>, transition: TransitionId) -> bool {
        self.model
            .net
            .arcs_of(transition, ArcDir::Inhibitor)
            .all(|arc| {
                marking
                    .get(arc.place)
                    .map_or(0usize, TokenBag::total_count)
                    < arc.weight
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn backtrack_requirements(
        &self,
        reqs: &[(PlaceId, bool, TokenPattern, Expr)],
        idx: usize,
        state: &HigherOrderState,
        input_rem: &mut [TokenBag<DataVal>],
        binding: &mut BTreeMap<String, DataVal>,
        out: &mut BTreeSet<BTreeMap<String, DataVal>>,
    ) {
        if out.len() >= self.config.max_bindings_per_transition {
            return;
        }
        if idx == reqs.len() {
            out.insert(binding.clone());
            return;
        }
        let (place, consumes, pattern, mult_expr) = &reqs[idx];
        let env = Self::overlay_env(&state.vars, binding);
        let Some(mult) = Self::eval_mult(mult_expr, &env) else {
            return;
        };
        let p_idx = place.index();
        if p_idx >= input_rem.len() {
            return;
        }

        match pattern {
            TokenPattern::Wildcard => {
                if *consumes {
                    let available = input_rem[p_idx].total_count();
                    if available < mult {
                        return;
                    }
                    let snapshot = input_rem[p_idx].clone();
                    let mut left = mult;
                    for (val, &cnt) in snapshot.entries() {
                        if left == 0 {
                            break;
                        }
                        let take = cnt.min(left);
                        let _ = input_rem[p_idx].remove(val, take);
                        left -= take;
                    }
                    self.backtrack_requirements(reqs, idx + 1, state, input_rem, binding, out);
                    input_rem[p_idx] = snapshot;
                } else if state.marking[p_idx].total_count() >= mult {
                    self.backtrack_requirements(reqs, idx + 1, state, input_rem, binding, out);
                }
            }
            TokenPattern::Exact(val) => {
                if *consumes {
                    if !input_rem[p_idx].remove(val, mult) {
                        return;
                    }
                    self.backtrack_requirements(reqs, idx + 1, state, input_rem, binding, out);
                    input_rem[p_idx].insert(val.clone(), mult);
                } else if state.marking[p_idx].contains(val, mult) {
                    self.backtrack_requirements(reqs, idx + 1, state, input_rem, binding, out);
                }
            }
            TokenPattern::Bind(var) => {
                if let Some(existing) = binding.get(var).cloned() {
                    if *consumes {
                        if !input_rem[p_idx].remove(&existing, mult) {
                            return;
                        }
                        self.backtrack_requirements(reqs, idx + 1, state, input_rem, binding, out);
                        input_rem[p_idx].insert(existing, mult);
                    } else if state.marking[p_idx].contains(&existing, mult) {
                        self.backtrack_requirements(reqs, idx + 1, state, input_rem, binding, out);
                    }
                } else {
                    let source_bag = if *consumes {
                        &input_rem[p_idx]
                    } else {
                        &state.marking[p_idx]
                    };
                    let candidates: Vec<DataVal> = source_bag
                        .entries()
                        .iter()
                        .filter(|&(_, &cnt)| cnt >= mult)
                        .map(|(v, _)| v.clone())
                        .collect();
                    for cand in candidates {
                        if out.len() >= self.config.max_bindings_per_transition {
                            return;
                        }
                        if *consumes && !input_rem[p_idx].remove(&cand, mult) {
                            continue;
                        }
                        binding.insert(var.clone(), cand.clone());
                        self.backtrack_requirements(reqs, idx + 1, state, input_rem, binding, out);
                        binding.remove(var);
                        if *consumes {
                            input_rem[p_idx].insert(cand, mult);
                        }
                    }
                }
            }
        }
    }

    fn collect_requirements(&self, transition: TransitionId) -> Vec<(PlaceId, bool, TokenPattern, Expr)> {
        let mut reqs = Vec::new();
        for arc in self.model.net.arcs_for(transition) {
            let consumes = match arc.direction {
                ArcDir::Input => true,
                ArcDir::Read => false,
                _ => continue,
            };
            if let Some(data) = &arc.kind.data
                && !data.input_patterns.is_empty()
            {
                for term in &data.input_patterns {
                    reqs.push((arc.place, consumes, term.pattern.clone(), term.multiplicity.clone()));
                }
            } else {
                reqs.push((
                    arc.place,
                    consumes,
                    TokenPattern::Exact(DataVal::Unit),
                    Expr::const_int(arc.weight as i64),
                ));
            }
        }
        reqs
    }

    fn insert_with_capacity(
        &self,
        bag: &mut TokenBag<DataVal>,
        place: PlaceId,
        val: DataVal,
        count: usize,
    ) -> bool {
        if count == 0 {
            return true;
        }
        let (cap, policy) = self.model.net.place(place).map_or(
            (None, CapacityPolicy::Reject),
            |p| (p.kind.capacity, p.kind.capacity_policy),
        );
        let current = bag.total_count();
        match policy {
            CapacityPolicy::Clamp => {
                let allowed = match cap {
                    Some(limit) if current > limit => {
                        // Match `UniversalNet::add_with_policy` clamping semantics
                        // when an initial marking already exceeds capacity.
                        let mut excess = current - limit;
                        let vals: Vec<DataVal> = bag.distinct_values().cloned().collect();
                        for v in vals.into_iter().rev() {
                            if excess == 0 {
                                break;
                            }
                            let drop_n = bag.count_of(&v).min(excess);
                            let _ = bag.remove(&v, drop_n);
                            excess -= drop_n;
                        }
                        0
                    }
                    Some(limit) => limit.saturating_sub(current).min(count),
                    None => count,
                };
                bag.insert(val, allowed);
                true
            }
            CapacityPolicy::Reject => {
                let Some(next) = current.checked_add(count) else {
                    return false;
                };
                if cap.is_some_and(|limit| next > limit) {
                    return false;
                }
                bag.insert(val, count);
                true
            }
        }
    }

    /// Execute Phase 1 pre-removals only (`Input`, drain `Broadcast` sources,
    /// `Reset`) leaving `state.vars` intact for intermediate newly-enabled checks.
    #[cfg(feature = "timed")]
    pub(crate) fn consume_only(
        &self,
        state: &HigherOrderState,
        mode: &FiredMode,
    ) -> Option<HigherOrderState> {
        let transition = mode.transition;
        if transition.index() >= self.model.net.num_transitions() {
            return None;
        }
        let env = Self::overlay_env(&state.vars, &mode.binding);
        let mut next_marking = state.marking.clone();
        for arc in self.model.net.arcs_of(transition, ArcDir::Input) {
            let p_idx = arc.place.index();
            if p_idx >= next_marking.len() {
                return None;
            }
            if let Some(data) = &arc.kind.data
                && !data.input_patterns.is_empty()
            {
                for term in &data.input_patterns {
                    let mult = Self::eval_mult(&term.multiplicity, &env)?;
                    match &term.pattern {
                        TokenPattern::Exact(val) => {
                            if !next_marking.0[p_idx].remove(val, mult) {
                                return None;
                            }
                        }
                        TokenPattern::Bind(var) => {
                            let val = mode.binding.get(var)?;
                            if !next_marking.0[p_idx].remove(val, mult) {
                                return None;
                            }
                        }
                        TokenPattern::Wildcard => {
                            if next_marking.0[p_idx].total_count() < mult {
                                return None;
                            }
                            let snap = next_marking.0[p_idx].clone();
                            let mut left = mult;
                            for (val, &cnt) in snap.entries() {
                                if left == 0 {
                                    break;
                                }
                                let take = cnt.min(left);
                                let _ = next_marking.0[p_idx].remove(val, take);
                                left -= take;
                            }
                        }
                    }
                }
            } else if !next_marking.0[p_idx].remove(&DataVal::Unit, arc.weight) {
                return None;
            }
        }
        for arc in self.model.net.arcs_for(transition) {
            if matches!(arc.direction, ArcDir::Broadcast { .. }) {
                let from_idx = arc.place.index();
                if from_idx < next_marking.len() {
                    next_marking.0[from_idx].clear();
                }
            }
        }
        for arc in self.model.net.arcs_of(transition, ArcDir::Reset) {
            if let Some(bag) = next_marking.get_mut(arc.place) {
                bag.clear();
            }
        }
        Some(HigherOrderState {
            marking: next_marking,
            vars: state.vars.clone(),
        })
    }

    fn apply_domain_policy(&self, name: &str, value: DataVal) -> Option<DataVal> {
        let Some(&(lo, hi)) = self.model.data_store.domains.get(name) else {
            return Some(value);
        };
        match value {
            DataVal::Int(n) if n < lo || n > hi => match self.config.domain_policy {
                DomainOverflowPolicy::Reject => None,
                DomainOverflowPolicy::Clamp => Some(DataVal::Int(n.clamp(lo, hi))),
                DomainOverflowPolicy::Unknown => Some(DataVal::Unknown),
            },
            other => Some(other),
        }
    }
}

impl TransitionSystem for HigherOrderNetView<'_> {
    type State = HigherOrderState;
    type Action = FiredMode;

    fn enabled_actions(&self, state: &Self::State) -> Vec<Self::Action> {
        let mut best_priority: Option<i32> = None;
        let mut actions = Vec::new();

        for transition in &self.model.net.transitions {
            if !self.check_inhibitors(&state.marking, transition.id) {
                continue;
            }
            let reqs = self.collect_requirements(transition.id);
            let mut input_rem = state.marking.0.clone();
            let mut binding = BTreeMap::new();
            let mut bindings = BTreeSet::new();
            self.backtrack_requirements(&reqs, 0, state, &mut input_rem, &mut binding, &mut bindings);

            let mut valid_modes = Vec::new();
            for cand in bindings {
                if !self.guards_allow(transition.id, &state.vars, &cand) {
                    continue;
                }
                let mode = FiredMode {
                    transition: transition.id,
                    binding: cand,
                };
                if self.fire_action(state, &mode).is_some() {
                    valid_modes.push(mode);
                }
            }

            if valid_modes.is_empty() {
                continue;
            }

            if self.config.enforce_priority {
                let prio = transition.kind.priority;
                match best_priority {
                    None => {
                        best_priority = Some(prio);
                        actions.extend(valid_modes);
                    }
                    Some(best) if prio > best => {
                        best_priority = Some(prio);
                        actions.clear();
                        actions.extend(valid_modes);
                    }
                    Some(best) if prio == best => {
                        actions.extend(valid_modes);
                    }
                    Some(_) => {}
                }
            } else {
                actions.extend(valid_modes);
            }
        }

        actions
    }

    fn fire_action(&self, state: &Self::State, mode: &Self::Action) -> Option<Self::State> {
        let transition = mode.transition;
        if transition.index() >= self.model.net.num_transitions() {
            return None;
        }
        if !self.check_inhibitors(&state.marking, transition) {
            return None;
        }
        if !self.guards_allow(transition, &state.vars, &mode.binding) {
            return None;
        }

        let env = Self::overlay_env(&state.vars, &mode.binding);
        let mut next_marking = state.marking.clone();

        // 1. Validate reads and consume inputs.
        for arc in self.model.net.arcs_for(transition) {
            match arc.direction {
                ArcDir::Input | ArcDir::Read => {
                    let consumes = arc.direction == ArcDir::Input;
                    let p_idx = arc.place.index();
                    if p_idx >= next_marking.len() {
                        return None;
                    }
                    if let Some(data) = &arc.kind.data
                        && !data.input_patterns.is_empty()
                    {
                        for term in &data.input_patterns {
                            let mult = Self::eval_mult(&term.multiplicity, &env)?;
                            match &term.pattern {
                                TokenPattern::Exact(val) => {
                                    if consumes {
                                        if !next_marking.0[p_idx].remove(val, mult) {
                                            return None;
                                        }
                                    } else if !state.marking[p_idx].contains(val, mult) {
                                        return None;
                                    }
                                }
                                TokenPattern::Bind(var) => {
                                    let val = mode.binding.get(var)?;
                                    if consumes {
                                        if !next_marking.0[p_idx].remove(val, mult) {
                                            return None;
                                        }
                                    } else if !state.marking[p_idx].contains(val, mult) {
                                        return None;
                                    }
                                }
                                TokenPattern::Wildcard => {
                                    if consumes {
                                        if next_marking.0[p_idx].total_count() < mult {
                                            return None;
                                        }
                                        let snap = next_marking.0[p_idx].clone();
                                        let mut left = mult;
                                        for (val, &cnt) in snap.entries() {
                                            if left == 0 {
                                                break;
                                            }
                                            let take = cnt.min(left);
                                            let _ = next_marking.0[p_idx].remove(val, take);
                                            left -= take;
                                        }
                                    } else if state.marking[p_idx].total_count() < mult {
                                        return None;
                                    }
                                }
                            }
                        }
                    } else if consumes {
                        if !next_marking.0[p_idx].remove(&DataVal::Unit, arc.weight) {
                            return None;
                        }
                    } else if !state.marking[p_idx].contains(&DataVal::Unit, arc.weight) {
                        return None;
                    }
                }
                _ => {}
            }
        }

        // Phase 1b: Capture and zero broadcast sources, then apply resets before outputs.
        let mut moves: Vec<(PlaceId, TokenBag<DataVal>)> = Vec::new();
        for arc in self.model.net.arcs_for(transition) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let from_idx = arc.place.index();
                if from_idx >= next_marking.len() || to.index() >= next_marking.len() {
                    return None;
                }
                if !next_marking.0[from_idx].is_empty() {
                    let moved = std::mem::take(&mut next_marking.0[from_idx]);
                    moves.push((to, moved));
                }
            }
        }
        for arc in self.model.net.arcs_of(transition, ArcDir::Reset) {
            if let Some(bag) = next_marking.get_mut(arc.place) {
                bag.clear();
            }
        }

        // Phase 2: Produce outputs, then deliver captured broadcasts.
        for arc in self.model.net.arcs_of(transition, ArcDir::Output) {
            let p_idx = arc.place.index();
            if p_idx >= next_marking.len() {
                return None;
            }
            if let Some(data) = &arc.kind.data
                && !data.output_terms.is_empty()
            {
                for term in &data.output_terms {
                    let mult = Self::eval_mult(&term.multiplicity, &env)?;
                    let val = DataVal::from_scalar_val(&eval_expr(&term.value, &env));
                    if let Some(sort) = self
                        .model
                        .net
                        .place(arc.place)
                        .and_then(|p| p.kind.color_sort.as_ref())
                        && !value_matches_sort(&val, sort)
                    {
                        return None;
                    }
                    if !self.insert_with_capacity(&mut next_marking.0[p_idx], arc.place, val, mult) {
                        return None;
                    }
                }
            } else if !self.insert_with_capacity(
                &mut next_marking.0[p_idx],
                arc.place,
                DataVal::Unit,
                arc.weight,
            ) {
                return None;
            }
        }
        for (to, moved) in moves {
            let to_idx = to.index();
            for (val, cnt) in moved.entries() {
                if !self.insert_with_capacity(&mut next_marking.0[to_idx], to, val.clone(), *cnt) {
                    return None;
                }
            }
        }

        // 5. Apply simultaneous variable updates, drops, and havocs.
        let mut next_vars = state.vars.clone();
        let mut pending_updates: Vec<(String, DataVal)> = Vec::new();
        if let Some(tr) = self.model.net.transition(transition)
            && let Some(data) = &tr.kind.data
            && let Some(upd) = &data.update
        {
            for (k, expr) in upd {
                let val = DataVal::from_scalar_val(&eval_expr(expr, &env));
                pending_updates.push((k.clone(), val));
            }
        }
        for arc in self.model.net.arcs_for(transition) {
            if let Some(data) = &arc.kind.data
                && let Some(upd) = &data.update
            {
                for (k, expr) in upd {
                    let val = DataVal::from_scalar_val(&eval_expr(expr, &env));
                    pending_updates.push((k.clone(), val));
                }
            }
        }
        for (name, val) in pending_updates {
            let checked = self.apply_domain_policy(&name, val)?;
            next_vars.insert(name, checked);
        }
        for arc in self.model.net.arcs_for(transition) {
            if let Some(data) = &arc.kind.data {
                for name in &data.drop_vars {
                    next_vars.remove(name);
                }
                for name in &data.havoc_vars {
                    next_vars.insert(name.clone(), DataVal::Unknown);
                }
            }
        }

        Some(HigherOrderState {
            marking: next_marking,
            vars: next_vars,
        })
    }
}

impl UniversalModel {
    /// Explore this model directly with P/T, DPN, and numeric-token CPN semantics.
    pub fn explore_higher_order(
        &self,
        analysis: &AnalysisConfig,
        mut ho: HigherOrderConfig,
    ) -> Result<ReachabilityGraph<HigherOrderState, FiredMode>, HigherOrderError> {
        ho.enforce_priority |= self.profiles.has_priority();
        let view = HigherOrderNetView::new(self, ho)?;
        let initial = HigherOrderState::from_model(self)?;
        Ok(explore_ts(&view, initial, analysis))
    }
}

/// Built-in higher-order verification backend executing P/T, DPN, and bounded
/// numeric/colored-token CPN models directly without dropping color or data.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinHigherOrderBackend {
    pub analysis: AnalysisConfig,
    pub ho: HigherOrderConfig,
}

impl BuiltinHigherOrderBackend {
    /// Construct a built-in higher-order backend with explicit configs.
    pub fn new(analysis: AnalysisConfig, ho: HigherOrderConfig) -> Self {
        Self { analysis, ho }
    }
}

fn format_mode(model: &UniversalModel, mode: &FiredMode) -> BackendTraceStep {
    let base = model
        .net
        .transition(mode.transition)
        .map_or_else(|| format!("t{}", mode.transition.index()), |t| t.name.clone());
    let external_id = if mode.binding.is_empty() {
        base
    } else {
        let pairs: Vec<String> = mode
            .binding
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        format!("{base}{{{}}}", pairs.join(","))
    };
    BackendTraceStep {
        transition: Some(mode.transition),
        external_id,
        delay: None,
    }
}

fn evaluate_higher_order_query<S>(
    backend_id: &'static str,
    model: &UniversalModel,
    graph: &ReachabilityGraph<S, FiredMode>,
    degradations: DegradationReport,
    query: &QuerySpec,
    state_of: impl Fn(&S) -> &HigherOrderState,
) -> BackendResult {
    let overall = degradations.overall_kind();
    let semantics_preserved =
        matches!(overall, ApproximationKind::Exact | ApproximationKind::Extension);
    let over_approx = overall == ApproximationKind::OverApprox;
    let under_approx = overall == ApproximationKind::UnderApprox;

    match query {
        QuerySpec::DeadlockFreedom => {
            if !semantics_preserved {
                return BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unknown,
                    witness: Vec::new(),
                    degradations,
                    summary: "deadlock check inconclusive under non-exact abstraction".to_string(),
                };
            }
            let deadlocks = find_deadlocks(graph, |s| model.net.is_deadlock(&state_of(s).marking));
            if let Some(&first_dead) = deadlocks.first() {
                let witness = graph
                    .trace_to(first_dead)
                    .iter()
                    .map(|m| format_mode(model, m))
                    .collect();
                BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Violated,
                    witness,
                    degradations,
                    summary: format!("found {} reachable deadlock state(s)", deadlocks.len()),
                }
            } else if !graph.truncated {
                BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Satisfied,
                    witness: Vec::new(),
                    degradations,
                    summary: format!(
                        "deadlock-free across {} reachable state(s)",
                        graph.state_count()
                    ),
                }
            } else {
                BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unknown,
                    witness: Vec::new(),
                    degradations,
                    summary: "exploration truncated before proving deadlock freedom".to_string(),
                }
            }
        }
        QuerySpec::ReachableMarking { required_tokens } => {
            if required_tokens
                .keys()
                .any(|p| p.index() >= model.net.num_places())
            {
                return BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unsupported,
                    witness: Vec::new(),
                    degradations,
                    summary: "unknown place id in required_tokens".to_string(),
                };
            }
            let hit = graph.states.iter().enumerate().find(|(_, raw)| {
                let state = state_of(raw);
                required_tokens
                    .iter()
                    .all(|(&p, &min)| state.marking[p].total_count() >= min)
            });
            if let Some((idx, _)) = hit {
                if semantics_preserved || under_approx {
                    let witness = graph
                        .trace_to(idx)
                        .iter()
                        .map(|m| format_mode(model, m))
                        .collect();
                    BackendResult {
                        backend: backend_id.to_string(),
                        verdict: BackendVerdict::Satisfied,
                        witness,
                        degradations,
                        summary: "target marking is reachable".to_string(),
                    }
                } else {
                    BackendResult {
                        backend: backend_id.to_string(),
                        verdict: BackendVerdict::Unknown,
                        witness: Vec::new(),
                        degradations,
                        summary: "target marking reached only in non-exact abstraction"
                            .to_string(),
                    }
                }
            } else if !graph.truncated && (semantics_preserved || over_approx) {
                BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Violated,
                    witness: Vec::new(),
                    degradations,
                    summary: "target marking is unreachable".to_string(),
                }
            } else {
                BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unknown,
                    witness: Vec::new(),
                    degradations,
                    summary: "reachability query inconclusive".to_string(),
                }
            }
        }
        QuerySpec::PlaceBound { place } => {
            if place.index() >= model.net.num_places() {
                return BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unsupported,
                    witness: Vec::new(),
                    degradations,
                    summary: "unknown place id".to_string(),
                };
            }
            let max_tok = graph
                .states
                .iter()
                .map(|raw| state_of(raw).marking[*place].total_count())
                .max()
                .unwrap_or(0);
            if !graph.truncated && (semantics_preserved || over_approx) {
                BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Satisfied,
                    witness: Vec::new(),
                    degradations,
                    summary: format!("max_tokens={max_tok}"),
                }
            } else {
                BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unknown,
                    witness: Vec::new(),
                    degradations,
                    summary: "place bound query inconclusive".to_string(),
                }
            }
        }
        QuerySpec::Ctl { .. } | QuerySpec::Ltl { .. } | QuerySpec::Raw { .. } => BackendResult {
            backend: backend_id.to_string(),
            verdict: BackendVerdict::Unsupported,
            witness: Vec::new(),
            degradations,
            summary: "query kind not supported by built-in higher-order backend".to_string(),
        },
    }
}

impl PnBackend for BuiltinHigherOrderBackend {
    fn backend_id(&self) -> &'static str {
        "unipn-builtin-higher-order"
    }

    fn supported_profiles(&self) -> UnipnProfile {
        let base = UnipnProfile::LPN
            | ProfileFlag::ExtendedArcs
            | ProfileFlag::Priority
            | ProfileFlag::Color
            | ProfileFlag::Data;
        #[cfg(feature = "timed")]
        {
            base | ProfileFlag::Time
        }
        #[cfg(not(feature = "timed"))]
        {
            base
        }
    }

    fn verify(&self, model: &UniversalModel, query: &QuerySpec) -> BackendResult {
        #[cfg(feature = "timed")]
        {
            let has_time = model.profiles.has_timing()
                || model.net.transitions.iter().any(|t| t.kind.timing.is_some());
            if has_time {
                let mut degradations = model.degradations.clone();
                let (no_stoch, stoch_deg) = model.forget_stochastic();
                degradations.extend(stoch_deg);
                let (working, prio_deg) = no_stoch.forget_priorities();
                degradations.extend(prio_deg);

                let has_arc_time = working.profiles.contains(ProfileFlag::ArcTime)
                    || working.net.arcs().iter().any(|arc| {
                        arc.kind
                            .timing
                            .as_ref()
                            .is_some_and(|at| at.age_interval.is_some())
                    });
                if has_arc_time {
                    degradations.record(
                        self.backend_id(),
                        Some(ProfileFlag::ArcTime),
                        ApproximationKind::OverApprox,
                        "arc age intervals relaxed because timed higher-order SCG only models transition firing intervals",
                    );
                }

                let has_non_enabling = working.net.transitions.iter().any(|t| {
                    t.kind
                        .timing
                        .as_ref()
                        .is_some_and(|ts| ts.policy != super::gtspn::ClockPolicy::EnablingMemory)
                });
                if has_non_enabling {
                    degradations.record(
                        self.backend_id(),
                        None,
                        ApproximationKind::Incomplete,
                        "AgeMemory/Resampling clock policy cannot be represented in timed higher-order SCG",
                    );
                }

                if working
                    .net
                    .transitions
                    .iter()
                    .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.core.is_some()))
                {
                    degradations.record(
                        self.backend_id(),
                        None,
                        ApproximationKind::Incomplete,
                        "core bindings cannot be represented in timed higher-order SCG",
                    );
                }

                if working
                    .net
                    .transitions
                    .iter()
                    .any(|t| t.kind.timing.as_ref().is_some_and(|ts| ts.urgent))
                {
                    degradations.record(
                        self.backend_id(),
                        None,
                        ApproximationKind::OverApprox,
                        "transition urgency dropped when executing timed higher-order SCG",
                    );
                }

                let graph = match working.explore_timed_higher_order(
                    &self.analysis,
                    self.ho,
                    crate::analysis::tpn::NewlyEnabled::Atomic,
                ) {
                    Ok(g) => g,
                    Err(err) => {
                        degradations.record(
                            self.backend_id(),
                            None,
                            ApproximationKind::Incomplete,
                            err.to_string(),
                        );
                        return BackendResult {
                            backend: self.backend_id().to_string(),
                            verdict: BackendVerdict::Unknown,
                            witness: Vec::new(),
                            degradations,
                            summary: err.to_string(),
                        };
                    }
                };
                return evaluate_higher_order_query(
                    self.backend_id(),
                    &working,
                    &graph,
                    degradations,
                    query,
                    |sc| &sc.state,
                );
            }
        }

        let (no_time, time_deg) = model.forget_timing();
        let mut degradations = model.degradations.clone();
        degradations.extend(time_deg);

        let graph = match no_time.explore_higher_order(&self.analysis, self.ho) {
            Ok(g) => g,
            Err(err) => {
                degradations.record(
                    self.backend_id(),
                    None,
                    ApproximationKind::Incomplete,
                    err.to_string(),
                );
                return BackendResult {
                    backend: self.backend_id().to_string(),
                    verdict: BackendVerdict::Unknown,
                    witness: Vec::new(),
                    degradations,
                    summary: err.to_string(),
                };
            }
        };

        evaluate_higher_order_query(
            self.backend_id(),
            &no_time,
            &graph,
            degradations,
            query,
            |s| s,
        )
    }
}
