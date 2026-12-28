//! Unified higher-order execution engine supporting ordinary P/T nets,
//! Data Petri Nets (DPN), and numeric/colored token Petri nets (CPN) over one
//! [`UniversalModel`] without frontend-specific wrapper types.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::analysis::{
    ActionTransition, AnalysisConfig, ReachabilityGraph, TransitionSystem, explore_ts,
    find_deadlocks,
};
use crate::net::{ArcDir, CapacityPolicy, Marking, NodeLabel, PlaceId, TokenBag, TransitionId};

use super::backend::{BackendResult, BackendTraceStep, BackendVerdict, PnBackend, QuerySpec};
use super::expr::{ConcreteVal, DataVal, Expr, GuardResult, Val, eval_expr, eval_guard};
use super::hlpn::TokenPattern;
use super::lpn::UniversalModel;
use super::param::{TokenInit, value_matches_sort};
use super::profile::{ApproximationKind, DegradationReport, ProfileFlag, UnipnProfile};
use super::validate::ValidationError;

/// One fired transition paired with its concrete variable binding and any
/// nondeterministic wildcard token sub-bags consumed (empty for uncolored P/T
/// and DPN steps).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FiredMode {
    pub transition: TransitionId,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub binding: BTreeMap<String, DataVal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wildcard_consumed: Vec<((usize, usize), TokenBag<DataVal>)>,
}

impl FiredMode {
    /// Construct a plain mode carrying no binding or wildcard selection.
    pub fn plain(transition: TransitionId) -> Self {
        Self {
            transition,
            binding: BTreeMap::new(),
            wildcard_consumed: Vec::new(),
        }
    }

    /// Construct a mode carrying a concrete variable binding and no wildcard selection.
    pub fn new(transition: TransitionId, binding: BTreeMap<String, DataVal>) -> Self {
        Self {
            transition,
            binding,
            wildcard_consumed: Vec::new(),
        }
    }
}

/// Soundness diagnostics accumulated while exploring a [`HigherOrderNetView`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HigherOrderDiagnostics {
    /// True if `max_bindings_per_transition` cut off at least one valid mode.
    pub binding_cap_hit: bool,
    /// True if a transition actually fired while its guard evaluated to `GuardResult::Unknown`.
    pub unknown_guard_admitted: bool,
    /// True if `DomainOverflowPolicy::Unknown` widened an out-of-domain update to `Unknown`.
    pub domain_widened_to_unknown: bool,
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
    pub fn from_model<PL, TL, PE, TE, AE>(
        model: &UniversalModel<PL, TL, PE, TE, AE>,
    ) -> Result<Self, HigherOrderError> {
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

impl crate::net::CountMarkingView for HigherOrderState {
    fn num_places(&self) -> usize {
        self.marking.num_places()
    }

    fn tokens_opt(&self, place: PlaceId) -> Option<usize> {
        self.marking.tokens_opt(place)
    }

    fn is_empty_at(&self, place: PlaceId) -> bool {
        self.marking.is_empty_at(place)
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

struct ArcReq {
    tr_arc_pos: usize,
    term_idx: usize,
    place: PlaceId,
    consumes: bool,
    pattern: TokenPattern,
    mult_expr: Expr,
}

fn collect_expr_refs(expr: &Expr, out: &mut BTreeSet<String>) {
    match expr {
        Expr::Lit(_) | Expr::Param(_) => {}
        Expr::Ref(name) => {
            out.insert(name.clone());
        }
        Expr::BinOp { lhs, rhs, .. } => {
            collect_expr_refs(lhs, out);
            collect_expr_refs(rhs, out);
        }
    }
}

fn enumerate_subbags_inner(
    entries: &[(DataVal, usize)],
    idx: usize,
    remaining: usize,
    current: &mut TokenBag<DataVal>,
    limit: usize,
    out: &mut Vec<TokenBag<DataVal>>,
    cap_hit: &Cell<bool>,
) {
    if remaining == 0 {
        if out.len() >= limit {
            cap_hit.set(true);
            return;
        }
        out.push(current.clone());
        return;
    }
    if idx == entries.len() {
        return;
    }
    let suffix_max: usize = entries[idx..].iter().map(|(_, c)| *c).sum();
    if suffix_max < remaining {
        return;
    }
    let (val, cnt) = &entries[idx];
    let max_take = (*cnt).min(remaining);
    for take in 0..=max_take {
        if take > 0 {
            current.insert(val.clone(), take);
        }
        enumerate_subbags_inner(entries, idx + 1, remaining - take, current, limit, out, cap_hit);
        if take > 0 {
            let _ = current.remove(val, take);
        }
        if out.len() >= limit && cap_hit.get() {
            return;
        }
    }
}

fn enumerate_subbags(
    bag: &TokenBag<DataVal>,
    mult: usize,
    limit: usize,
    cap_hit: &Cell<bool>,
) -> Vec<TokenBag<DataVal>> {
    let entries: Vec<(DataVal, usize)> = bag
        .entries()
        .iter()
        .map(|(v, &c)| (v.clone(), c))
        .collect();
    let mut current = TokenBag::new();
    let mut out = Vec::new();
    enumerate_subbags_inner(&entries, 0, mult, &mut current, limit.max(1), &mut out, cap_hit);
    out
}

/// Action-generic execution view over [`UniversalModel`] supporting P/T, DPN,
/// and numeric/colored-token CPN semantics natively.
pub struct HigherOrderNetView<'a, PL = String, TL = String, PE = (), TE = (), AE = ()> {
    model: &'a UniversalModel<PL, TL, PE, TE, AE>,
    config: HigherOrderConfig,
    binding_cap_hit: Cell<bool>,
    unknown_guard_admitted: Cell<bool>,
    domain_widened_to_unknown: Cell<bool>,
}

impl<'a, PL, TL, PE, TE, AE> HigherOrderNetView<'a, PL, TL, PE, TE, AE> {
    /// Validate `model` and construct an executable higher-order view.
    pub fn new(
        model: &'a UniversalModel<PL, TL, PE, TE, AE>,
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
            if let Some(timing) = &tr.timing
                && timing.param_interval.as_ref().is_some_and(|pi| pi.has_params())
            {
                return Err(HigherOrderError::UninstantiatedParameters);
            }
            if tr.has_data_params() {
                return Err(HigherOrderError::UninstantiatedParameters);
            }
            if tr.guard.is_none() && tr.ext.guard_expr.is_some() {
                return Err(HigherOrderError::OpaqueExpression {
                    detail: format!(
                        "transition '{}' has opaque guard_expr without structured guard",
                        tr.name
                    ),
                });
            }
        }
        for (idx, arc) in model.net.arcs().iter().enumerate() {
            if let Some(data) = &arc.inscription {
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
        Ok(Self {
            model,
            config,
            binding_cap_hit: Cell::new(false),
            unknown_guard_admitted: Cell::new(false),
            domain_widened_to_unknown: Cell::new(false),
        })
    }

    /// Return accumulated soundness diagnostics from execution queries on this view.
    pub fn diagnostics(&self) -> HigherOrderDiagnostics {
        HigherOrderDiagnostics {
            binding_cap_hit: self.binding_cap_hit.get(),
            unknown_guard_admitted: self.unknown_guard_admitted.get(),
            domain_widened_to_unknown: self.domain_widened_to_unknown.get(),
        }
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
    ) -> GuardResult {
        let env = Self::overlay_env(vars, binding);
        let mut combined = GuardResult::True;
        if let Some(tr) = self.model.net.transition(transition)
            && let Some(guard) = &tr.guard
        {
            match eval_guard(guard, &env) {
                GuardResult::False => return GuardResult::False,
                GuardResult::Unknown => combined = GuardResult::Unknown,
                GuardResult::True => {}
            }
        }
        for arc in self.model.net.arcs_for(transition) {
            if let Some(data) = &arc.inscription
                && let Some(guard) = &data.guard
            {
                match eval_guard(guard, &env) {
                    GuardResult::False => return GuardResult::False,
                    GuardResult::Unknown => combined = GuardResult::Unknown,
                    GuardResult::True => {}
                }
            }
        }
        combined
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
        transition: TransitionId,
        reqs: &[ArcReq],
        idx: usize,
        state: &HigherOrderState,
        input_rem: &mut [TokenBag<DataVal>],
        binding: &mut BTreeMap<String, DataVal>,
        wildcards: &mut Vec<((usize, usize), TokenBag<DataVal>)>,
        out: &mut BTreeSet<FiredMode>,
    ) {
        if idx == reqs.len() {
            if !self
                .guards_allow(transition, &state.vars, binding)
                .is_not_false()
            {
                return;
            }
            let mode = FiredMode {
                transition,
                binding: binding.clone(),
                wildcard_consumed: wildcards.clone(),
            };
            if out.contains(&mode) {
                return;
            }
            if out.len() >= self.config.max_bindings_per_transition {
                self.binding_cap_hit.set(true);
                return;
            }
            out.insert(mode);
            return;
        }
        if out.len() >= self.config.max_bindings_per_transition && self.binding_cap_hit.get() {
            return;
        }
        let req = &reqs[idx];
        let env = Self::overlay_env(&state.vars, binding);
        let Some(mult) = Self::eval_mult(&req.mult_expr, &env) else {
            return;
        };
        let p_idx = req.place.index();
        if p_idx >= input_rem.len() {
            return;
        }

        match &req.pattern {
            TokenPattern::Wildcard => {
                if req.consumes {
                    let available = input_rem[p_idx].total_count();
                    if available < mult {
                        return;
                    }
                    let only_unit = input_rem[p_idx].entries().len() == 1
                        && input_rem[p_idx].entries().contains_key(&DataVal::Unit);
                    if only_unit {
                        let _ = input_rem[p_idx].remove(&DataVal::Unit, mult);
                        self.backtrack_requirements(
                            transition,
                            reqs,
                            idx + 1,
                            state,
                            input_rem,
                            binding,
                            wildcards,
                            out,
                        );
                        input_rem[p_idx].insert(DataVal::Unit, mult);
                    } else {
                        let subbag_limit = self.config.max_bindings_per_transition.saturating_mul(4).max(16);
                        let subbags = enumerate_subbags(
                            &input_rem[p_idx],
                            mult,
                            subbag_limit,
                            &self.binding_cap_hit,
                        );
                        for chosen in subbags {
                            let snapshot = input_rem[p_idx].clone();
                            let mut ok = true;
                            for (val, &cnt) in chosen.entries() {
                                if !input_rem[p_idx].remove(val, cnt) {
                                    ok = false;
                                    break;
                                }
                            }
                            if ok {
                                wildcards.push(((req.tr_arc_pos, req.term_idx), chosen));
                                self.backtrack_requirements(
                                    transition,
                                    reqs,
                                    idx + 1,
                                    state,
                                    input_rem,
                                    binding,
                                    wildcards,
                                    out,
                                );
                                wildcards.pop();
                            }
                            input_rem[p_idx] = snapshot;
                            if out.len() >= self.config.max_bindings_per_transition
                                && self.binding_cap_hit.get()
                            {
                                return;
                            }
                        }
                    }
                } else if state.marking[p_idx].total_count() >= mult {
                    self.backtrack_requirements(
                        transition,
                        reqs,
                        idx + 1,
                        state,
                        input_rem,
                        binding,
                        wildcards,
                        out,
                    );
                }
            }
            TokenPattern::Exact(val) => {
                if req.consumes {
                    if !input_rem[p_idx].remove(val, mult) {
                        return;
                    }
                    self.backtrack_requirements(
                        transition,
                        reqs,
                        idx + 1,
                        state,
                        input_rem,
                        binding,
                        wildcards,
                        out,
                    );
                    input_rem[p_idx].insert(val.clone(), mult);
                } else if state.marking[p_idx].contains(val, mult) {
                    self.backtrack_requirements(
                        transition,
                        reqs,
                        idx + 1,
                        state,
                        input_rem,
                        binding,
                        wildcards,
                        out,
                    );
                }
            }
            TokenPattern::Bind(var) => {
                if let Some(existing) = binding.get(var).cloned() {
                    if req.consumes {
                        if !input_rem[p_idx].remove(&existing, mult) {
                            return;
                        }
                        self.backtrack_requirements(
                            transition,
                            reqs,
                            idx + 1,
                            state,
                            input_rem,
                            binding,
                            wildcards,
                            out,
                        );
                        input_rem[p_idx].insert(existing, mult);
                    } else if state.marking[p_idx].contains(&existing, mult) {
                        self.backtrack_requirements(
                            transition,
                            reqs,
                            idx + 1,
                            state,
                            input_rem,
                            binding,
                            wildcards,
                            out,
                        );
                    }
                } else {
                    let source_bag = if req.consumes {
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
                        if req.consumes && !input_rem[p_idx].remove(&cand, mult) {
                            continue;
                        }
                        binding.insert(var.clone(), cand.clone());
                        self.backtrack_requirements(
                            transition,
                            reqs,
                            idx + 1,
                            state,
                            input_rem,
                            binding,
                            wildcards,
                            out,
                        );
                        binding.remove(var);
                        if req.consumes {
                            input_rem[p_idx].insert(cand, mult);
                        }
                        if out.len() >= self.config.max_bindings_per_transition
                            && self.binding_cap_hit.get()
                        {
                            return;
                        }
                    }
                }
            }
        }
    }

    fn collect_requirements(&self, transition: TransitionId) -> Vec<ArcReq> {
        let mut reqs = Vec::new();
        for (tr_arc_pos, arc) in self.model.net.arcs_for(transition).enumerate() {
            let consumes = match arc.direction {
                ArcDir::Input => true,
                ArcDir::Read => false,
                _ => continue,
            };
            if let Some(data) = &arc.inscription
                && !data.input_patterns.is_empty()
            {
                for (term_idx, term) in data.input_patterns.iter().enumerate() {
                    reqs.push(ArcReq {
                        tr_arc_pos,
                        term_idx,
                        place: arc.place,
                        consumes,
                        pattern: term.pattern.clone(),
                        mult_expr: term.multiplicity.clone(),
                    });
                }
            } else {
                reqs.push(ArcReq {
                    tr_arc_pos,
                    term_idx: 0,
                    place: arc.place,
                    consumes,
                    pattern: TokenPattern::Exact(DataVal::Unit),
                    mult_expr: Expr::const_int(arc.weight as i64),
                });
            }
        }

        // Topologically sort so any `Bind(v)` precedes requirements whose dynamic
        // multiplicity references `v`, breaking ties by (Exact, Bind, Wildcard).
        let n = reqs.len();
        if n <= 1 {
            return reqs;
        }
        let tier = |p: &TokenPattern| match p {
            TokenPattern::Exact(_) => 0u8,
            TokenPattern::Bind(_) => 1u8,
            TokenPattern::Wildcard => 2u8,
        };
        let mut binders: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, req) in reqs.iter().enumerate() {
            if let TokenPattern::Bind(var) = &req.pattern {
                binders.entry(var.clone()).or_default().push(i);
            }
        }
        let mut deps: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut indegree = vec![0usize; n];
        for (i, req) in reqs.iter().enumerate() {
            let mut refs = BTreeSet::new();
            collect_expr_refs(&req.mult_expr, &mut refs);
            for var in refs {
                if let Some(srcs) = binders.get(&var)
                    && let Some(&first_src) = srcs.first()
                    && first_src != i
                {
                    deps[first_src].push(i);
                    indegree[i] += 1;
                }
            }
        }
        let mut ready: BTreeSet<(u8, usize, usize, usize)> = BTreeSet::new();
        for (i, &deg) in indegree.iter().enumerate() {
            if deg == 0 {
                ready.insert((tier(&reqs[i].pattern), reqs[i].tr_arc_pos, reqs[i].term_idx, i));
            }
        }
        let mut order = Vec::with_capacity(n);
        let mut placed = vec![false; n];
        while let Some((_, _, _, cur)) = ready.pop_first() {
            placed[cur] = true;
            order.push(cur);
            for &nxt in &deps[cur] {
                indegree[nxt] -= 1;
                if indegree[nxt] == 0 {
                    ready.insert((
                        tier(&reqs[nxt].pattern),
                        reqs[nxt].tr_arc_pos,
                        reqs[nxt].term_idx,
                        nxt,
                    ));
                }
            }
        }
        if order.len() < n {
            let mut rem: Vec<usize> = (0..n).filter(|&i| !placed[i]).collect();
            rem.sort_by_key(|&i| (tier(&reqs[i].pattern), reqs[i].tr_arc_pos, reqs[i].term_idx));
            order.extend(rem);
        }
        let mut slots: Vec<Option<ArcReq>> = reqs.into_iter().map(Some).collect();
        order.into_iter().map(|i| slots[i].take().unwrap()).collect()
    }

    fn insert_with_capacity_observed<
        O: crate::analysis::StepObserver<crate::analysis::StepDiagnostic>,
    >(
        &self,
        bag: &mut TokenBag<DataVal>,
        place: PlaceId,
        transition: TransitionId,
        val: DataVal,
        count: usize,
        observer: &mut O,
    ) -> bool {
        if count == 0 {
            return true;
        }
        let (cap, policy) = self.model.net.place(place).map_or(
            (None, CapacityPolicy::Reject),
            |p| (p.capacity.limit, p.capacity.policy),
        );
        let current = bag.total_count();
        match policy {
            CapacityPolicy::Clamp => {
                let allowed = match cap {
                    Some(limit) if current > limit => {
                        observer.on_event(crate::analysis::StepDiagnostic::CapacityClamp(
                            crate::analysis::CapacityClampEvent {
                                place,
                                transition,
                                pre_tokens: current,
                                added: count,
                                capacity: limit,
                            },
                        ));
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
                    Some(limit) => {
                        if current.saturating_add(count) > limit {
                            observer.on_event(crate::analysis::StepDiagnostic::CapacityClamp(
                                crate::analysis::CapacityClampEvent {
                                    place,
                                    transition,
                                    pre_tokens: current,
                                    added: count,
                                    capacity: limit,
                                },
                            ));
                        }
                        limit.saturating_sub(current).min(count)
                    }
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
        for (tr_arc_pos, arc) in self.model.net.arcs_for(transition).enumerate() {
            if arc.direction != ArcDir::Input {
                continue;
            }
            let p_idx = arc.place.index();
            if p_idx >= next_marking.len() {
                return None;
            }
            if let Some(data) = &arc.inscription
                && !data.input_patterns.is_empty()
            {
                for (term_idx, term) in data.input_patterns.iter().enumerate() {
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
                            if let Some((_, chosen)) = mode
                                .wildcard_consumed
                                .iter()
                                .find(|(k, _)| *k == (tr_arc_pos, term_idx))
                            {
                                if chosen.total_count() != mult {
                                    return None;
                                }
                                for (val, &cnt) in chosen.entries() {
                                    if !next_marking.0[p_idx].remove(val, cnt) {
                                        return None;
                                    }
                                }
                            } else {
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

    fn apply_domain_policy_observed<
        O: crate::analysis::StepObserver<crate::analysis::StepDiagnostic>,
    >(
        &self,
        transition: TransitionId,
        name: &str,
        value: DataVal,
        observer: &mut O,
    ) -> Option<DataVal> {
        let Some(&(lo, hi)) = self.model.data_store.domains.get(name) else {
            return Some(value);
        };
        match value {
            DataVal::Int(n) if n < lo || n > hi => match self.config.domain_policy {
                DomainOverflowPolicy::Reject => None,
                DomainOverflowPolicy::Clamp => Some(DataVal::Int(n.clamp(lo, hi))),
                DomainOverflowPolicy::Unknown => {
                    self.domain_widened_to_unknown.set(true);
                    observer.on_event(crate::analysis::StepDiagnostic::DomainWidened {
                        transition,
                        var: name.to_string(),
                    });
                    Some(DataVal::Unknown)
                }
            },
            other => Some(other),
        }
    }

    fn fire_action_observed_inner<
        O: crate::analysis::StepObserver<crate::analysis::StepDiagnostic>,
    >(
        &self,
        state: &HigherOrderState,
        mode: &FiredMode,
        observer: &mut O,
    ) -> Option<HigherOrderState> {
        let transition = mode.transition;
        if transition.index() >= self.model.net.num_transitions() {
            return None;
        }
        if !self.check_inhibitors(&state.marking, transition) {
            return None;
        }
        let guard_res = self.guards_allow(transition, &state.vars, &mode.binding);
        if guard_res == GuardResult::False {
            return None;
        }

        let env = Self::overlay_env(&state.vars, &mode.binding);
        let mut next_marking = state.marking.clone();

        // 1. Validate reads and consume inputs.
        for (tr_arc_pos, arc) in self.model.net.arcs_for(transition).enumerate() {
            match arc.direction {
                ArcDir::Input | ArcDir::Read => {
                    let consumes = arc.direction == ArcDir::Input;
                    let p_idx = arc.place.index();
                    if p_idx >= next_marking.len() {
                        return None;
                    }
                    if let Some(data) = &arc.inscription
                        && !data.input_patterns.is_empty()
                    {
                        for (term_idx, term) in data.input_patterns.iter().enumerate() {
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
                                        if let Some((_, chosen)) = mode
                                            .wildcard_consumed
                                            .iter()
                                            .find(|(k, _)| *k == (tr_arc_pos, term_idx))
                                        {
                                            if chosen.total_count() != mult {
                                                return None;
                                            }
                                            for (val, &cnt) in chosen.entries() {
                                                if !next_marking.0[p_idx].remove(val, cnt) {
                                                    return None;
                                                }
                                            }
                                        } else {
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
            if let Some(data) = &arc.inscription
                && !data.output_terms.is_empty()
            {
                for term in &data.output_terms {
                    let mult = Self::eval_mult(&term.multiplicity, &env)?;
                    let val = DataVal::from_scalar_val(&eval_expr(&term.value, &env));
                    if let Some(sort) = self
                        .model
                        .net
                        .place(arc.place)
                        .and_then(|p| p.ext.color_sort.as_ref())
                        && !value_matches_sort(&val, sort)
                    {
                        return None;
                    }
                    if !self.insert_with_capacity_observed(
                        &mut next_marking.0[p_idx],
                        arc.place,
                        transition,
                        val,
                        mult,
                        observer,
                    ) {
                        return None;
                    }
                }
            } else if !self.insert_with_capacity_observed(
                &mut next_marking.0[p_idx],
                arc.place,
                transition,
                DataVal::Unit,
                arc.weight,
                observer,
            ) {
                return None;
            }
        }
        for (to, moved) in moves {
            let to_idx = to.index();
            for (val, cnt) in moved.entries() {
                if let Some(sort) = self
                    .model
                    .net
                    .place(to)
                    .and_then(|p| p.ext.color_sort.as_ref())
                    && !value_matches_sort(val, sort)
                {
                    return None;
                }
                if !self.insert_with_capacity_observed(
                    &mut next_marking.0[to_idx],
                    to,
                    transition,
                    val.clone(),
                    *cnt,
                    observer,
                ) {
                    return None;
                }
            }
        }

        // 5. Apply simultaneous variable updates, drops, and havocs.
        let mut next_vars = state.vars.clone();
        let mut pending_updates: Vec<(String, DataVal)> = Vec::new();
        if let Some(tr) = self.model.net.transition(transition)
            && let Some(upd) = &tr.update
        {
            for (k, expr) in upd {
                let val = DataVal::from_scalar_val(&eval_expr(expr, &env));
                pending_updates.push((k.clone(), val));
            }
        }
        for arc in self.model.net.arcs_for(transition) {
            if let Some(data) = &arc.inscription
                && let Some(upd) = &data.update
            {
                for (k, expr) in upd {
                    let val = DataVal::from_scalar_val(&eval_expr(expr, &env));
                    pending_updates.push((k.clone(), val));
                }
            }
        }
        for (name, val) in pending_updates {
            let checked = self.apply_domain_policy_observed(transition, &name, val, observer)?;
            next_vars.insert(name, checked);
        }
        for arc in self.model.net.arcs_for(transition) {
            if let Some(data) = &arc.inscription {
                for name in &data.drop_vars {
                    next_vars.remove(name);
                }
                for name in &data.havoc_vars {
                    next_vars.insert(name.clone(), DataVal::Unknown);
                }
            }
        }

        if guard_res == GuardResult::Unknown {
            self.unknown_guard_admitted.set(true);
            observer.on_event(crate::analysis::StepDiagnostic::UnknownGuardAdmitted { transition });
        }
        Some(HigherOrderState {
            marking: next_marking,
            vars: next_vars,
        })
    }
}

impl<PL, TL, PE, TE, AE> TransitionSystem for HigherOrderNetView<'_, PL, TL, PE, TE, AE> {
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
            let mut wildcards = Vec::new();
            let mut modes = BTreeSet::new();
            self.backtrack_requirements(
                transition.id,
                &reqs,
                0,
                state,
                &mut input_rem,
                &mut binding,
                &mut wildcards,
                &mut modes,
            );

            let mut valid_modes = Vec::new();
            for mode in modes {
                if self.fire_action(state, &mode).is_some() {
                    valid_modes.push(mode);
                }
            }

            if valid_modes.is_empty() {
                continue;
            }

            if self.config.enforce_priority {
                let prio = transition.priority;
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
        self.fire_action_observed_inner(state, mode, &mut ())
    }
}

impl<PL, TL, PE, TE, AE> crate::analysis::ObservableTransitionSystem
    for HigherOrderNetView<'_, PL, TL, PE, TE, AE>
{
    type Event = crate::analysis::StepDiagnostic;

    fn fire_observed<O: crate::analysis::StepObserver<Self::Event>>(
        &self,
        state: &Self::State,
        action: &Self::Action,
        observer: &mut O,
    ) -> Option<Self::State> {
        let prev_cap = self.binding_cap_hit.get();
        let next = self.fire_action_observed_inner(state, action, observer);
        if !prev_cap && self.binding_cap_hit.get() {
            observer.on_event(crate::analysis::StepDiagnostic::BindingCapHit {
                transition: action.transition,
            });
        }
        next
    }
}

pub(crate) fn apply_ho_diagnostics(
    backend_id: &'static str,
    diag: HigherOrderDiagnostics,
    truncated: &mut bool,
    degradations: &mut DegradationReport,
) {
    if diag.binding_cap_hit {
        *truncated = true;
        degradations.record(
            backend_id,
            None,
            ApproximationKind::Incomplete,
            "max_bindings_per_transition cutoff hit during transition enabling enumeration",
        );
    }
    if diag.unknown_guard_admitted {
        degradations.record(
            backend_id,
            None,
            ApproximationKind::OverApprox,
            "one or more transitions fired under GuardResult::Unknown",
        );
    }
    if diag.domain_widened_to_unknown {
        degradations.record(
            backend_id,
            None,
            ApproximationKind::OverApprox,
            "DomainOverflowPolicy::Unknown widened an out-of-domain variable update",
        );
    }
}

impl<PL, TL, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Explore this model directly with P/T, DPN, and numeric-token CPN semantics.
    pub fn explore_higher_order(
        &self,
        analysis: &AnalysisConfig,
        mut ho: HigherOrderConfig,
    ) -> Result<ReachabilityGraph<HigherOrderState, FiredMode>, HigherOrderError> {
        ho.enforce_priority |= self.profiles.has_priority();
        let view = HigherOrderNetView::new(self, ho)?;
        let initial = HigherOrderState::from_model(self)?;
        let mut graph = explore_ts(&view, initial, analysis);
        if view.diagnostics().binding_cap_hit {
            graph.truncated = true;
        }
        Ok(graph)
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

    /// Verify `query` on any custom-labeled/extended [`UniversalModel`] directly
    /// without erasing domain payloads, treating any blocked state as a deadlock.
    pub fn verify_model<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
    ) -> BackendResult {
        self.verify_generic(model, query, |_| true)
    }

    /// Verify `query` on any custom-labeled/extended [`UniversalModel`] using a
    /// caller-supplied deadlock predicate evaluated on blocked states.
    pub fn verify_with_deadlock<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
        is_deadlock: impl Fn(&HigherOrderState) -> bool,
    ) -> BackendResult {
        self.verify_generic(model, query, is_deadlock)
    }
}

fn format_mode<PL, TL, PE, TE, AE>(
    model: &UniversalModel<PL, TL, PE, TE, AE>,
    mode: &FiredMode,
) -> BackendTraceStep {
    let base = model
        .net
        .transition(mode.transition)
        .map_or_else(|| format!("t{}", mode.transition.index()), |t| t.name.clone());
    let external_id = if mode.binding.is_empty() && mode.wildcard_consumed.is_empty() {
        base
    } else {
        let mut parts: Vec<String> = mode
            .binding
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        if !mode.wildcard_consumed.is_empty() {
            parts.push(format!("wildcards={}", mode.wildcard_consumed.len()));
        }
        format!("{base}{{{}}}", parts.join(","))
    };
    BackendTraceStep {
        transition: Some(mode.transition),
        external_id,
        delay: None,
    }
}

fn evaluate_higher_order_query<S, PL, TL, PE, TE, AE>(
    backend_id: &'static str,
    model: &UniversalModel<PL, TL, PE, TE, AE>,
    graph: &ReachabilityGraph<S, FiredMode>,
    degradations: DegradationReport,
    query: &QuerySpec,
    state_of: impl Fn(&S) -> &HigherOrderState,
    is_deadlock: impl Fn(&HigherOrderState) -> bool,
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
            let deadlocks = find_deadlocks(graph, |s| is_deadlock(state_of(s)));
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
        QuerySpec::DeadlockFreedomOutside { allowed_places } => {
            use crate::net::CountMarkingView;

            if allowed_places
                .iter()
                .any(|p| p.index() >= model.net.num_places())
            {
                return BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unsupported,
                    witness: Vec::new(),
                    degradations,
                    summary: "unknown place id in allowed_places".to_string(),
                };
            }
            if !semantics_preserved {
                return BackendResult {
                    backend: backend_id.to_string(),
                    verdict: BackendVerdict::Unknown,
                    witness: Vec::new(),
                    degradations,
                    summary: "deadlock check inconclusive under non-exact abstraction".to_string(),
                };
            }
            let deadlocks = find_deadlocks(graph, |s| {
                let st = state_of(s);
                st.has_tokens_outside(allowed_places) && is_deadlock(st)
            });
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
                        "deadlock-free outside allowed places across {} reachable state(s)",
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
        QuerySpec::Ctl { .. }
        | QuerySpec::Ltl { .. }
        | QuerySpec::Raw { .. }
        | QuerySpec::BoundedReachability { .. }
        | QuerySpec::SteadyState { .. }
        | QuerySpec::TransientProb { .. }
        | QuerySpec::ParamSynthesis { .. } => BackendResult {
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
        self.verify_generic(model, query, |_| true)
    }

    fn verify_labeled<PL: Clone + NodeLabel, TL: Clone + NodeLabel, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
    ) -> BackendResult {
        self.verify_generic(model, query, |_| true)
    }
}

impl BuiltinHigherOrderBackend {
    fn verify_generic<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
        is_deadlock: impl Fn(&HigherOrderState) -> bool,
    ) -> BackendResult {
        #[cfg(feature = "timed")]
        {
            let has_time = model.profiles.has_timing()
                || model.net.transitions.iter().any(|t| t.timing.is_some());
            if has_time {
                let mut degradations = model.degradations.clone();
                let (no_stoch, stoch_deg) = model.forget_stochastic();
                degradations.extend(stoch_deg);
                let (working, prio_deg) = no_stoch.forget_priorities();
                degradations.extend(prio_deg);

                let has_arc_time = working.profiles.contains(ProfileFlag::ArcTime)
                    || working.net.arcs().iter().any(|arc| {
                        arc.timing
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
                    t.timing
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
                    .any(|t| t.timing.as_ref().is_some_and(|ts| ts.urgent))
                {
                    degradations.record(
                        self.backend_id(),
                        None,
                        ApproximationKind::OverApprox,
                        "transition urgency dropped when executing timed higher-order SCG",
                    );
                }

                let space = match crate::analysis::tpn::TimedHigherOrderSpace::new(
                    &working,
                    self.ho,
                    crate::analysis::tpn::NewlyEnabled::Atomic,
                ) {
                    Ok(s) => s,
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
                let initial = match space.initial_class() {
                    Ok(c) => c,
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
                let mut graph = explore_ts(&space, initial, &self.analysis);
                apply_ho_diagnostics(
                    self.backend_id(),
                    space.diagnostics(),
                    &mut graph.truncated,
                    &mut degradations,
                );
                return evaluate_higher_order_query(
                    self.backend_id(),
                    &working,
                    &graph,
                    degradations,
                    query,
                    |sc| &sc.state,
                    is_deadlock,
                );
            }
        }

        let (no_time, time_deg) = model.forget_timing();
        let mut degradations = model.degradations.clone();
        degradations.extend(time_deg);

        let mut ho = self.ho;
        ho.enforce_priority |= no_time.profiles.has_priority();
        let view = match HigherOrderNetView::new(&no_time, ho) {
            Ok(v) => v,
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
        let initial = match HigherOrderState::from_model(&no_time) {
            Ok(s) => s,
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
        let mut graph = explore_ts(&view, initial, &self.analysis);
        apply_ho_diagnostics(
            self.backend_id(),
            view.diagnostics(),
            &mut graph.truncated,
            &mut degradations,
        );

        evaluate_higher_order_query(
            self.backend_id(),
            &no_time,
            &graph,
            degradations,
            query,
            |s| s,
            is_deadlock,
        )
    }
}
