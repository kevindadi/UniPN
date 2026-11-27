//! Execution semantics and colored reachability explorer for [`HlnNet`].
//!
//! Supports both standalone [`HlnNet`] graphs (with `Guard`, `Update`, `Havoc`,
//! `Broadcast`, and mutex/condvar primitives) and custom outer transition
//! systems via [`Semantics`] and [`explore_hln`].

use std::collections::{BTreeMap, HashMap, VecDeque};

use crate::analysis::{AnalysisConfig, ReachabilityGraph, SearchStrategy, Semantics};
use crate::cvn::expr::{ConcreteVal, GuardResult, Val, eval_expr, eval_guard};
use crate::net::{ArcDir, PlaceId, TransitionId};

use super::kinds::{HlnArcKind, HlnNet, HlnResource, HlnTransitionKind};
use super::symmetry::state_key;
use super::token::{HlnState, HlnVal, LockHoldMode, WaitTag};

impl HlnNet {
    fn vars_as_cvn(state: &HlnState) -> BTreeMap<String, Val> {
        let _ = state;
        BTreeMap::new()
    }

    fn named_cvn_vars(&self, state: &HlnState) -> BTreeMap<String, Val> {
        let mut out = Self::vars_as_cvn(state);
        for p in &self.places {
            if let crate::net::PlaceClass::Resource(HlnResource::Var { id, name } | HlnResource::Atomic { id, name }) = &p.kind {
                if let Some(v) = state.vars.get(id) {
                    out.insert(name.clone(), v.to_cvn_val());
                }
            }
        }
        out
    }

    fn var_id_by_name(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for p in &self.places {
            if let crate::net::PlaceClass::Resource(HlnResource::Var { id, name } | HlnResource::Atomic { id, name }) = &p.kind {
                out.insert(name.clone(), *id);
            }
        }
        out
    }

    /// Enumerate all enabled `(TransitionId, Option<u32> /* bound tid */, HlnState)`
    /// successors for standalone `HlnNet` models.
    pub fn enabled_colored(&self, state: &HlnState) -> Vec<(TransitionId, Option<u32>, HlnState)> {
        let mut out = Vec::new();
        let var_map = self.named_cvn_vars(state);
        let id_of_var = self.var_id_by_name();

        for tr in &self.transitions {
            let t = tr.id;
            // Structural read/inhibitor & resource input checks first.
            let mut read_ok = true;
            let mut ctrl_inputs: Vec<(PlaceId, Option<usize>)> = Vec::new();
            let mut res_inputs: Vec<(PlaceId, usize)> = Vec::new();

            for arc in self.arcs_for(t) {
                match arc.direction {
                    ArcDir::Read => {
                        if state.marking.tokens(arc.place) < arc.weight {
                            read_ok = false;
                            break;
                        }
                    }
                    ArcDir::Inhibitor => {
                        if state.marking.tokens(arc.place) >= arc.weight {
                            read_ok = false;
                            break;
                        }
                    }
                    ArcDir::Input => {
                        if let HlnArcKind::Guard(g) = &arc.kind {
                            if eval_guard(g, &var_map) == GuardResult::False {
                                read_ok = false;
                                break;
                            }
                        }
                        if self.is_control_place(arc.place) {
                            ctrl_inputs.push((arc.place, tr.kind.resource_id));
                        } else {
                            res_inputs.push((arc.place, arc.weight));
                        }
                    }
                    ArcDir::Output | ArcDir::Reset | ArcDir::Broadcast { .. } => {}
                }
            }
            if !read_ok {
                continue;
            }
            if res_inputs
                .iter()
                .any(|&(p, w)| state.marking.tokens(p) < w)
            {
                continue;
            }

            // Choose binding tokens for the primary control place (if any).
            if let Some(&(ctrl_in, _)) = ctrl_inputs.first() {
                let toks = state.tokens_at(ctrl_in);
                if toks.is_empty() {
                    continue;
                }
                // Check if there is a second distinct control input place (e.g. Notify waking a waiter).
                if ctrl_inputs.len() >= 2 {
                    let wake_in = ctrl_inputs[1].0;
                    let waiters = state.tokens_at(wake_in);
                    for tok in toks {
                        for wtok in waiters {
                            if let Some(next) = self.fire_bound(
                                state,
                                t,
                                Some((ctrl_in, tok.tid)),
                                Some((wake_in, wtok.tid)),
                                &var_map,
                                &id_of_var,
                            ) {
                                out.push((t, Some(tok.tid), next));
                            }
                        }
                    }
                } else {
                    for tok in toks {
                        if let Some(next) = self.fire_bound(
                            state,
                            t,
                            Some((ctrl_in, tok.tid)),
                            None,
                            &var_map,
                            &id_of_var,
                        ) {
                            out.push((t, Some(tok.tid), next));
                        }
                    }
                }
            } else if let Some(next) =
                self.fire_bound(state, t, None, None, &var_map, &id_of_var)
            {
                out.push((t, None, next));
            }
        }

        out
    }

    pub fn is_control_place(&self, pid: PlaceId) -> bool {
        matches!(
            self.place(pid).map(|p| &p.kind),
            Some(crate::net::PlaceClass::Control(_))
        )
    }

    fn fire_bound(
        &self,
        state: &HlnState,
        t: TransitionId,
        primary: Option<(PlaceId, u32)>,
        secondary: Option<(PlaceId, u32)>,
        var_map: &BTreeMap<String, Val>,
        id_of_var: &BTreeMap<String, usize>,
    ) -> Option<HlnState> {
        let tr = self.transition(t)?;
        let mut next = state.clone();

        // 1. Take control tokens & consume resource inputs.
        let mut moving_primary = if let Some((pin, tid)) = primary {
            let tok = next.take_control_token(pin, tid)?;
            if matches!(
                tr.kind.kind,
                HlnTransitionKind::Lock
                    | HlnTransitionKind::ReadLock
                    | HlnTransitionKind::WriteLock
                    | HlnTransitionKind::CondvarReacquire
            ) && let Some(res_id) = tr.kind.resource_id
                && matches!(
                    tr.kind.kind,
                    HlnTransitionKind::Lock | HlnTransitionKind::WriteLock
                )
                && tok.holds_lock(res_id)
            {
                // Reentrant double lock stays observable in `held_locks` / contention.
            }
            Some(tok)
        } else {
            None
        };

        let mut moving_secondary = if let Some((win, wtid)) = secondary {
            Some(next.take_control_token(win, wtid)?)
        } else {
            None
        };

        for arc in self.arcs_of(t, ArcDir::Input) {
            if !self.is_control_place(arc.place) {
                let cur = next.marking.tokens(arc.place);
                if cur < arc.weight {
                    return None;
                }
                next.marking.set(arc.place, cur - arc.weight);
                if let Some(crate::net::PlaceClass::Resource(HlnResource::Mutex { id, .. })) =
                    self.place(arc.place).map(|p| &p.kind)
                    && let Some(tok) = moving_primary.as_mut()
                {
                    tok.held_locks.insert(*id, LockHoldMode::Exclusive);
                    next.mutexes.insert(*id, Some(tok.tid));
                }
            }
        }

        // Update lock tracking on CondvarWaitEnter / Unlock transitions.
        match tr.kind.kind {
            HlnTransitionKind::Unlock | HlnTransitionKind::CondvarWaitEnter => {
                if let (Some(res_id), Some(tok)) = (tr.kind.resource_id, moving_primary.as_mut()) {
                    tok.held_locks.remove(&res_id);
                    next.mutexes.insert(res_id, None);
                }
                if tr.kind.kind == HlnTransitionKind::CondvarWaitEnter
                    && let (Some(cv_id), Some(lock_id), Some(tok)) = (
                        tr.kind.condvar_id,
                        tr.kind.resource_id,
                        moving_primary.as_mut(),
                    )
                {
                    tok.wait_tag = Some(WaitTag::Condvar {
                        condvar: cv_id,
                        lock: lock_id,
                    });
                }
            }
            HlnTransitionKind::CondvarNotify => {
                if let Some(wtok) = moving_secondary.as_mut() {
                    if let Some(WaitTag::Condvar { lock, .. }) = wtok.wait_tag {
                        wtok.wait_tag = Some(WaitTag::Mutex(lock));
                    } else {
                        wtok.wait_tag = None;
                    }
                }
            }
            HlnTransitionKind::CondvarReacquire => {
                if let Some(tok) = moving_primary.as_mut() {
                    tok.wait_tag = None;
                }
            }
            _ => {}
        }

        // Record `reached` when bound to a function statement.
        if let (Some(fid), Some(sid_idx)) = (tr.kind.func_id, tr.kind.sid_idx) {
            next.reached.insert((fid, sid_idx));
        }

        // 2. Produce resource outputs & control outputs (bounded).
        let mut ctrl_outputs: Vec<PlaceId> = Vec::new();
        for arc in self.arcs_of(t, ArcDir::Output) {
            if self.is_control_place(arc.place) {
                ctrl_outputs.push(arc.place);
            } else {
                let is_var_update = matches!(
                    self.place(arc.place).map(|p| &p.kind),
                    Some(crate::net::PlaceClass::Resource(
                        HlnResource::Var { .. } | HlnResource::Atomic { .. }
                    ))
                ) && matches!(arc.kind, HlnArcKind::Update(_) | HlnArcKind::Havoc(_));
                if !is_var_update {
                    let produced = next.marking.tokens(arc.place).checked_add(arc.weight)?;
                    if self.capacity_of(arc.place).is_some_and(|cap| produced > cap) {
                        return None;
                    }
                    next.marking.set(arc.place, produced);
                }
            }
            match &arc.kind {
                HlnArcKind::Update(upd) => {
                    for (name, expr) in upd {
                        let val = eval_expr(expr, var_map);
                        let Some(&vid) = id_of_var.get(name) else {
                            continue;
                        };
                        if let Val::Concrete(ConcreteVal::Int(_)) = &val {
                            // Standalone integer update OK.
                        }
                        next.vars.insert(vid, HlnVal::from_cvn_val(&val));
                    }
                }
                HlnArcKind::Havoc(names) => {
                    for name in names {
                        if let Some(&vid) = id_of_var.get(name) {
                            next.vars.insert(vid, HlnVal::Unknown);
                        }
                    }
                }
                _ => {}
            }
        }

        if let Some(tok) = moving_primary {
            if let Some(&out_p) = ctrl_outputs.first() {
                next.put_control_token(out_p, tok);
            }
        }
        if let Some(wtok) = moving_secondary {
            if let Some(&w_out) = ctrl_outputs.get(1).or_else(|| ctrl_outputs.first()) {
                next.put_control_token(w_out, wtok);
            }
        }

        // 3. Apply first-class Broadcast arcs (moving colored tokens intact!).
        for arc in self.arcs_for(t) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let mut drained = next.drain_control_tokens(arc.place);
                for mut wtok in drained.drain(..) {
                    if let Some(WaitTag::Condvar { lock, .. }) = wtok.wait_tag {
                        wtok.wait_tag = Some(WaitTag::Mutex(lock));
                    } else {
                        wtok.wait_tag = None;
                    }
                    next.put_control_token(to, wtok);
                }
            }
        }

        // 4. Resets.
        for arc in self.arcs_of(t, ArcDir::Reset) {
            next.drain_control_tokens(arc.place);
        }

        Some(next)
    }
}

impl Semantics for HlnNet {
    type State = HlnState;

    fn can_fire(&self, state: &Self::State, transition: TransitionId) -> bool {
        self.enabled_colored(state)
            .iter()
            .any(|(t, _, _)| *t == transition)
    }

    fn fire_enabled(&self, state: &Self::State, transition: TransitionId) -> Option<Self::State> {
        self.enabled_colored(state)
            .into_iter()
            .find(|(t, _, _)| *t == transition)
            .map(|(_, _, next)| next)
    }
}

/// Explore all reachable colored markings of `net`, deduplicating by canonical
/// [`symmetry::state_key`] and preserving per-thread distinct edges in
/// [`ReachabilityGraph<HlnState>`].
pub fn explore_hln(
    net: &HlnNet,
    initial: HlnState,
    config: &AnalysisConfig,
) -> ReachabilityGraph<HlnState> {
    let mut states = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut edges: Vec<(usize, usize, TransitionId)> = Vec::new();
    let mut preds: Vec<Option<(usize, TransitionId)>> = Vec::new();
    let mut blocked: Vec<usize> = Vec::new();
    let mut truncated = false;

    seen.insert(state_key(&initial), 0);
    states.push(initial);
    preds.push(None);
    let mut pending = VecDeque::from([0usize]);

    while let Some(idx) = match config.strategy {
        SearchStrategy::Bfs => pending.pop_front(),
        SearchStrategy::Dfs => pending.pop_back(),
    } {
        let state = states[idx].clone();
        let succs = net.enabled_colored(&state);
        if succs.is_empty() {
            blocked.push(idx);
            continue;
        }
        for (tr, _tid, next) in succs {
            let key = state_key(&next);
            let target = if let Some(&existing) = seen.get(&key) {
                existing
            } else {
                if states.len() >= config.max_states {
                    truncated = true;
                    continue;
                }
                let id = states.len();
                seen.insert(key, id);
                states.push(next);
                preds.push(Some((idx, tr)));
                pending.push_back(id);
                id
            };
            edges.push((idx, target, tr));
        }
    }

    ReachabilityGraph::from_parts(states, edges, 0, blocked, truncated, preds)
}
