//! Logic-driven concurrency bug detection via CTL and fair-LTL obligations.
//!
//! Instead of baking ad-hoc error gadgets (e.g. `LostSignal` trap places) into
//! the Petri net, the net expresses faithful operational semantics only and this
//! module synthesizes temporal-logic obligations over reachable states:
//!
//! - **Global deadlock**: `AG(!is_deadlock)`
//! - **Lost wakeup (doomed condvar wait)**: `AG(at_wait(t, p) -> EF(!at_wait(t, p)))`
//! - **Wake starvation (fair-LTL)**: `Fair => G(at_wait(t, p) -> F(!at_wait(t, p)))`
//! - **Partial deadlock**: `AG(thread_active(t) -> EF(!thread_active(t)))`
//! - **Acquire starvation (fair-LTL)**: `Fair => G(at_contend(t, p) -> F(!at_contend(t, p)))`
//! - **Resource/lock leak**: `AG(all_threads_finished -> all_locks_free)`
//! - **Double lock**: `AG(!reenters_held_lock)`
//! - **True-concurrency data race**: `AG(!concurrent_conflicting_var_access)`

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::analysis::temporal::{
    CtlFormula, FairnessConstraint, LassoTrace, LtlFormula, check_ctl_graph, check_ltl_graph,
};
use crate::analysis::ReachabilityGraph;
use crate::hln::{HlnNet, HlnResource, HlnState, HlnTransitionKind, LockHoldMode, WaitTag};
use crate::net::PlaceId;

/// Concurrency bug classes detected strictly via high-level logic obligations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BugKind {
    Deadlock,
    PartialDeadlock,
    LostWakeup,
    WakeStarvation,
    AcquireStarvation,
    ResourceLeak,
    DoubleLock,
    DataRace,
    WeakOrderingHazard,
}

impl BugKind {
    pub fn default_suite() -> Vec<BugKind> {
        vec![
            BugKind::Deadlock,
            BugKind::LostWakeup,
            BugKind::DoubleLock,
            BugKind::DataRace,
            BugKind::ResourceLeak,
        ]
    }

    pub fn full_suite() -> Vec<BugKind> {
        vec![
            BugKind::Deadlock,
            BugKind::PartialDeadlock,
            BugKind::LostWakeup,
            BugKind::WakeStarvation,
            BugKind::AcquireStarvation,
            BugKind::ResourceLeak,
            BugKind::DoubleLock,
            BugKind::DataRace,
            BugKind::WeakOrderingHazard,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            BugKind::Deadlock => "global deadlock",
            BugKind::PartialDeadlock => "partial thread deadlock",
            BugKind::LostWakeup => "lost condvar wakeup (doomed wait)",
            BugKind::WakeStarvation => "condvar wake starvation under fairness",
            BugKind::AcquireStarvation => "lock/resource acquire starvation under fairness",
            BugKind::ResourceLeak => "resource or lock leak on termination",
            BugKind::DoubleLock => "non-reentrant double lock",
            BugKind::DataRace => "concurrent unsynchronized shared-variable access",
            BugKind::WeakOrderingHazard => "insufficient atomic memory ordering for synchronization",
        }
    }
}

/// A detected violation of one generated temporal logic obligation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationViolation {
    pub kind: BugKind,
    pub formula: String,
    pub message: String,
    pub thread: Option<u32>,
    pub place: Option<PlaceId>,
    pub resource: Option<String>,
    pub trace: Option<LassoTrace>,
}

/// Abstract snapshot interface decoupling obligation checking from `HlnState` vs external engines.
pub trait ObligationStateView {
    /// Threads currently present on the net (`tid, place, wait_tag, held_locks`).
    fn is_deadlock_state(&self, state_idx: usize) -> bool;
    fn all_threads_finished(&self, state_idx: usize) -> bool;
    fn all_locks_restored(&self, state_idx: usize) -> bool;
    fn thread_ids(&self, state_idx: usize) -> Vec<u32>;
    fn thread_active(&self, state_idx: usize, tid: u32) -> bool;
    fn condvar_wait_sites(&self, state_idx: usize) -> Vec<(u32, PlaceId)>;
    fn at_condvar_wait(&self, state_idx: usize, tid: u32, place: PlaceId) -> bool;
    fn contend_sites(&self, state_idx: usize) -> Vec<(u32, PlaceId)>;
    fn at_contend(&self, state_idx: usize, tid: u32, place: PlaceId) -> bool;
    /// Whether thread `tid` contending at `place` currently has its resource
    /// resume transition enabled in `state_idx`. Used for strong fairness (`Compassion`)
    /// on `AcquireStarvation`. Defaults to `false`.
    fn contend_resume_enabled(&self, _state_idx: usize, _tid: u32, _place: PlaceId) -> bool {
        false
    }
    fn double_lock_detail(&self, state_idx: usize) -> Option<(u32, String)>;
    fn data_race_detail(&self, state_idx: usize) -> Option<String>;
    fn weak_ordering_hazard_detail(&self, _state_idx: usize) -> Option<String> {
        None
    }
}

/// Result of checking a requested suite of concurrency bug obligations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationReport {
    pub ok: bool,
    pub inconclusive: bool,
    pub checks_run: Vec<BugKind>,
    pub violations: Vec<ObligationViolation>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum ObsPred {
    IsDeadlock,
    ThreadActive(u32),
    AtCondvarWait(u32, PlaceId),
    AtContend(u32, PlaceId),
    NotAtContend(u32, PlaceId),
    ContendEnabled(u32, PlaceId),
    AllFinished,
    AllRestored,
    HasDoubleLock,
    HasDataRace,
    HasWeakOrderingHazard,
    ThreadTookStep(u32),
}

impl ObsPred {
    fn desc(&self) -> String {
        match self {
            Self::IsDeadlock => "deadlocked".into(),
            Self::ThreadActive(t) => format!("active(t{t})"),
            Self::AtCondvarWait(t, p) => format!("at_condvar_wait(t{t}, p{})", p.index()),
            Self::AtContend(t, p) => format!("at_contend(t{t}, p{})", p.index()),
            Self::NotAtContend(t, p) => format!("!at_contend(t{t}, p{})", p.index()),
            Self::ContendEnabled(t, p) => format!("contend_enabled(t{t}, p{})", p.index()),
            Self::AllFinished => "all_threads_finished".into(),
            Self::AllRestored => "all_locks_restored".into(),
            Self::HasDoubleLock => "double_lock".into(),
            Self::HasDataRace => "concurrent_data_race".into(),
            Self::HasWeakOrderingHazard => "weak_ordering_hazard".into(),
            Self::ThreadTookStep(t) => format!("stepped(t{t})"),
        }
    }
}

/// Evaluate concurrency bug obligations on any finite Kripke transition graph
/// exposing [`ObligationStateView`].
pub fn check_obligations_graph<V: ObligationStateView>(
    num_states: usize,
    initial: usize,
    edges: &[(usize, usize, usize)],
    truncated: bool,
    checks: &[BugKind],
    view: &V,
) -> ObligationReport {
    let active_checks = if checks.is_empty() {
        BugKind::default_suite()
    } else {
        checks.to_vec()
    };
    let mut violations = Vec::new();
    let eval_atom = |s: usize, atom: &ObsPred| -> bool {
        match atom {
            ObsPred::IsDeadlock => view.is_deadlock_state(s),
            ObsPred::ThreadActive(t) => view.thread_active(s, *t),
            ObsPred::AtCondvarWait(t, p) => view.at_condvar_wait(s, *t, *p),
            ObsPred::AtContend(t, p) => view.at_contend(s, *t, *p),
            ObsPred::NotAtContend(t, p) => !view.at_contend(s, *t, *p),
            ObsPred::ContendEnabled(t, p) => view.contend_resume_enabled(s, *t, *p),
            ObsPred::AllFinished => view.all_threads_finished(s),
            ObsPred::AllRestored => view.all_locks_restored(s),
            ObsPred::HasDoubleLock => view.double_lock_detail(s).is_some(),
            ObsPred::HasDataRace => view.data_race_detail(s).is_some(),
            ObsPred::HasWeakOrderingHazard => view.weak_ordering_hazard_detail(s).is_some(),
            ObsPred::ThreadTookStep(_) => true,
        }
    };

    // Pre-collect observed (tid, wait_place), (tid, contend_place), and active tids.
    let mut all_tids = BTreeSet::new();
    let mut cv_sites = BTreeSet::new();
    let mut ct_sites = BTreeSet::new();
    for s in 0..num_states {
        all_tids.extend(view.thread_ids(s));
        cv_sites.extend(view.condvar_wait_sites(s));
        ct_sites.extend(view.contend_sites(s));
    }

    let fairness: Vec<FairnessConstraint<ObsPred>> = all_tids
        .iter()
        .map(|&t| FairnessConstraint::Justice {
            atom: ObsPred::ThreadTookStep(t),
        })
        .collect();

    for &kind in &active_checks {
        match kind {
            BugKind::Deadlock => {
                let f = CtlFormula::Ag {
                    arg: Box::new(CtlFormula::Not {
                        arg: Box::new(CtlFormula::Atom {
                            atom: ObsPred::IsDeadlock,
                        }),
                    }),
                };
                let res = check_ctl_graph(num_states, initial, edges, &f, eval_atom, ObsPred::desc);
                if !res.satisfied {
                    violations.push(ObligationViolation {
                        kind,
                        formula: "AG(!deadlocked)".into(),
                        message: "reachable deadlock state where unfinished threads cannot proceed"
                            .into(),
                        thread: None,
                        place: None,
                        resource: None,
                        trace: res.trace,
                    });
                }
            }
            BugKind::PartialDeadlock => {
                for &tid in &all_tids {
                    let f = CtlFormula::Ag {
                        arg: Box::new(CtlFormula::Implies {
                            lhs: Box::new(CtlFormula::Atom {
                                atom: ObsPred::ThreadActive(tid),
                            }),
                            rhs: Box::new(CtlFormula::Ef {
                                arg: Box::new(CtlFormula::Not {
                                    arg: Box::new(CtlFormula::Atom {
                                        atom: ObsPred::ThreadActive(tid),
                                    }),
                                }),
                            }),
                        }),
                    };
                    let res =
                        check_ctl_graph(num_states, initial, edges, &f, eval_atom, ObsPred::desc);
                    if !res.satisfied {
                        violations.push(ObligationViolation {
                            kind,
                            formula: format!("AG(active(t{tid}) -> EF(!active(t{tid})))"),
                            message: format!(
                                "partial deadlock: thread t{tid} reaches a state from which it can never finish"
                            ),
                            thread: Some(tid),
                            place: None,
                            resource: None,
                            trace: res.trace,
                        });
                    }
                }
            }
            BugKind::LostWakeup => {
                for &(tid, place) in &cv_sites {
                    let f = CtlFormula::Ag {
                        arg: Box::new(CtlFormula::Implies {
                            lhs: Box::new(CtlFormula::Atom {
                                atom: ObsPred::AtCondvarWait(tid, place),
                            }),
                            rhs: Box::new(CtlFormula::Ef {
                                arg: Box::new(CtlFormula::Not {
                                    arg: Box::new(CtlFormula::Atom {
                                        atom: ObsPred::AtCondvarWait(tid, place),
                                    }),
                                }),
                            }),
                        }),
                    };
                    let res =
                        check_ctl_graph(num_states, initial, edges, &f, eval_atom, ObsPred::desc);
                    if !res.satisfied {
                        violations.push(ObligationViolation {
                            kind,
                            formula: format!(
                                "AG(at_wait(t{tid}, p{}) -> EF(!at_wait(t{tid}, p{})))",
                                place.index(),
                                place.index()
                            ),
                            message: format!(
                                "lost wakeup (doomed wait): thread t{tid} parked at p{} can never be woken along any future path",
                                place.index()
                            ),
                            thread: Some(tid),
                            place: Some(place),
                            resource: None,
                            trace: res.trace,
                        });
                    }
                }
            }
            BugKind::WakeStarvation => {
                for &(tid, place) in &cv_sites {
                    let f = LtlFormula::Always {
                        arg: Box::new(LtlFormula::Implies {
                            lhs: Box::new(LtlFormula::Atom {
                                atom: ObsPred::AtCondvarWait(tid, place),
                            }),
                            rhs: Box::new(LtlFormula::Eventually {
                                arg: Box::new(LtlFormula::Not {
                                    arg: Box::new(LtlFormula::Atom {
                                        atom: ObsPred::AtCondvarWait(tid, place),
                                    }),
                                }),
                            }),
                        }),
                    };
                    let res = check_ltl_graph(
                        num_states,
                        initial,
                        edges,
                        &f,
                        &fairness,
                        eval_atom,
                        ObsPred::desc,
                    );
                    if !res.satisfied {
                        violations.push(ObligationViolation {
                            kind,
                            formula: format!(
                                "Fair => G(at_wait(t{tid}, p{}) -> F(!at_wait(t{tid}, p{})))",
                                place.index(),
                                place.index()
                            ),
                            message: format!(
                                "wake starvation: even along fair executions thread t{tid} can remain parked at p{} forever",
                                place.index()
                            ),
                            thread: Some(tid),
                            place: Some(place),
                            resource: None,
                            trace: res.trace,
                        });
                    }
                }
            }
            BugKind::AcquireStarvation => {
                for &(tid, place) in &ct_sites {
                    let mut acq_fairness = fairness.clone();
                    acq_fairness.push(FairnessConstraint::Compassion {
                        enabled: ObsPred::ContendEnabled(tid, place),
                        taken: ObsPred::NotAtContend(tid, place),
                    });
                    let f = LtlFormula::Always {
                        arg: Box::new(LtlFormula::Implies {
                            lhs: Box::new(LtlFormula::Atom {
                                atom: ObsPred::AtContend(tid, place),
                            }),
                            rhs: Box::new(LtlFormula::Eventually {
                                arg: Box::new(LtlFormula::Not {
                                    arg: Box::new(LtlFormula::Atom {
                                        atom: ObsPred::AtContend(tid, place),
                                    }),
                                }),
                            }),
                        }),
                    };
                    let res = check_ltl_graph(
                        num_states,
                        initial,
                        edges,
                        &f,
                        &acq_fairness,
                        eval_atom,
                        ObsPred::desc,
                    );
                    if !res.satisfied {
                        violations.push(ObligationViolation {
                            kind,
                            formula: format!(
                                "Fair => G(at_contend(t{tid}, p{}) -> F(!at_contend(t{tid}, p{})))",
                                place.index(),
                                place.index()
                            ),
                            message: format!(
                                "acquire starvation: thread t{tid} contending at p{} can starve forever",
                                place.index()
                            ),
                            thread: Some(tid),
                            place: Some(place),
                            resource: None,
                            trace: res.trace,
                        });
                    }
                }
            }
            BugKind::ResourceLeak => {
                let f = CtlFormula::Ag {
                    arg: Box::new(CtlFormula::Implies {
                        lhs: Box::new(CtlFormula::Atom {
                            atom: ObsPred::AllFinished,
                        }),
                        rhs: Box::new(CtlFormula::Atom {
                            atom: ObsPred::AllRestored,
                        }),
                    }),
                };
                let res = check_ctl_graph(num_states, initial, edges, &f, eval_atom, ObsPred::desc);
                if !res.satisfied {
                    violations.push(ObligationViolation {
                        kind,
                        formula: "AG(all_threads_finished -> all_locks_restored)".into(),
                        message: "resource leak: threads terminate while a lock or permit remains held".into(),
                        thread: None,
                        place: None,
                        resource: None,
                        trace: res.trace,
                    });
                }
            }
            BugKind::DoubleLock => {
                let f = CtlFormula::Ag {
                    arg: Box::new(CtlFormula::Not {
                        arg: Box::new(CtlFormula::Atom {
                            atom: ObsPred::HasDoubleLock,
                        }),
                    }),
                };
                let res = check_ctl_graph(num_states, initial, edges, &f, eval_atom, ObsPred::desc);
                if !res.satisfied {
                    let bad_idx = res
                        .trace
                        .as_ref()
                        .and_then(|t| t.prefix_states.last().copied());
                    let detail = bad_idx.and_then(|s| view.double_lock_detail(s));
                    violations.push(ObligationViolation {
                        kind,
                        formula: "AG(!double_lock)".into(),
                        message: match &detail {
                            Some((tid, r)) => {
                                format!("non-reentrant double lock: thread t{tid} attempts to acquire '{r}' while already holding it")
                            }
                            None => "non-reentrant double lock detected".into(),
                        },
                        thread: detail.as_ref().map(|(t, _)| *t),
                        place: None,
                        resource: detail.map(|(_, r)| r),
                        trace: res.trace,
                    });
                }
            }
            BugKind::DataRace => {
                let f = CtlFormula::Ag {
                    arg: Box::new(CtlFormula::Not {
                        arg: Box::new(CtlFormula::Atom {
                            atom: ObsPred::HasDataRace,
                        }),
                    }),
                };
                let res = check_ctl_graph(num_states, initial, edges, &f, eval_atom, ObsPred::desc);
                if !res.satisfied {
                    let bad_idx = res
                        .trace
                        .as_ref()
                        .and_then(|t| t.prefix_states.last().copied());
                    let res_name = bad_idx.and_then(|s| view.data_race_detail(s));
                    violations.push(ObligationViolation {
                        kind,
                        formula: "AG(!concurrent_data_race)".into(),
                        message: match &res_name {
                            Some(r) => format!(
                                "data race: two distinct threads concurrently enable conflicting accesses on variable '{r}'"
                            ),
                            None => "concurrent data race detected".into(),
                        },
                        thread: None,
                        place: None,
                        resource: res_name,
                        trace: res.trace,
                    });
                }
            }
            BugKind::WeakOrderingHazard => {
                let f = CtlFormula::Ag {
                    arg: Box::new(CtlFormula::Not {
                        arg: Box::new(CtlFormula::Atom {
                            atom: ObsPred::HasWeakOrderingHazard,
                        }),
                    }),
                };
                let res = check_ctl_graph(num_states, initial, edges, &f, eval_atom, ObsPred::desc);
                if !res.satisfied {
                    let bad_idx = res
                        .trace
                        .as_ref()
                        .and_then(|t| t.prefix_states.last().copied());
                    let detail = bad_idx.and_then(|s| view.weak_ordering_hazard_detail(s));
                    violations.push(ObligationViolation {
                        kind,
                        formula: "AG(!weak_ordering_hazard)".into(),
                        message: match &detail {
                            Some(d) => format!("weak ordering hazard: {d}"),
                            None => "insufficient atomic memory ordering for cross-thread synchronization".into(),
                        },
                        thread: None,
                        place: None,
                        resource: detail,
                        trace: res.trace,
                    });
                }
            }
        }
    }

    ObligationReport {
        ok: violations.is_empty() && !truncated,
        inconclusive: violations.is_empty() && truncated,
        checks_run: active_checks,
        violations,
    }
}

/// Built-in [`ObligationStateView`] adapter for [`HlnNet`] + [`ReachabilityGraph<HlnState>`].
pub struct HlnObligationView<'a> {
    pub net: &'a HlnNet,
    pub graph: &'a ReachabilityGraph<HlnState>,
    deadlock_set: BTreeSet<usize>,
    init_locks: BTreeMap<PlaceId, usize>,
    var_names: BTreeMap<usize, String>,
    enabled_cache: Vec<Vec<(crate::net::TransitionId, Option<u32>, HlnState)>>,
}

impl<'a> HlnObligationView<'a> {
    pub fn new(net: &'a HlnNet, graph: &'a ReachabilityGraph<HlnState>) -> Self {
        let deadlock_set = graph
            .blocked
            .iter()
            .copied()
            .filter(|&idx| net.is_deadlock(&graph.states[idx].marking))
            .collect();
        let mut init_locks = BTreeMap::new();
        let mut var_names = BTreeMap::new();
        if let Some(s0) = graph.states.first() {
            for p in &net.places {
                match &p.kind {
                    crate::net::PlaceClass::Resource(HlnResource::Mutex { .. } | HlnResource::RwLock { .. }) => {
                        init_locks.insert(p.id, s0.marking.tokens(p.id));
                    }
                    crate::net::PlaceClass::Resource(HlnResource::Var { id, name }) => {
                        var_names.insert(*id, name.clone());
                    }
                    _ => {}
                }
            }
        }
        let enabled_cache = graph
            .states
            .iter()
            .map(|s| net.enabled_colored(s))
            .collect();
        Self {
            net,
            graph,
            deadlock_set,
            init_locks,
            var_names,
            enabled_cache,
        }
    }

    fn state(&self, idx: usize) -> &HlnState {
        &self.graph.states[idx]
    }
}

impl ObligationStateView for HlnObligationView<'_> {
    fn is_deadlock_state(&self, state_idx: usize) -> bool {
        self.deadlock_set.contains(&state_idx)
    }

    fn all_threads_finished(&self, state_idx: usize) -> bool {
        let st = self.state(state_idx);
        !st.all_tokens().any(|(pid, tok)| {
            !self.net.is_terminal(pid) && !st.finished.contains(&tok.tid)
        })
    }

    fn all_locks_restored(&self, state_idx: usize) -> bool {
        let st = self.state(state_idx);
        st.mutexes.values().all(Option::is_none)
            && self
                .init_locks
                .iter()
                .all(|(&pid, &cnt)| st.marking.tokens(pid) == cnt)
    }

    fn thread_ids(&self, state_idx: usize) -> Vec<u32> {
        let mut tids: BTreeSet<u32> = self
            .state(state_idx)
            .all_tokens()
            .map(|(_, tok)| tok.tid)
            .collect();
        tids.extend(self.state(state_idx).finished.iter().copied());
        tids.into_iter().collect()
    }

    fn thread_active(&self, state_idx: usize, tid: u32) -> bool {
        let st = self.state(state_idx);
        if st.finished.contains(&tid) {
            return false;
        }
        st.all_tokens()
            .any(|(pid, tok)| tok.tid == tid && !self.net.is_terminal(pid))
    }

    fn condvar_wait_sites(&self, state_idx: usize) -> Vec<(u32, PlaceId)> {
        self.state(state_idx)
            .all_tokens()
            .filter_map(|(pid, tok)| {
                matches!(tok.wait_tag, Some(WaitTag::Condvar { .. }))
                    .then_some((tok.tid, pid))
            })
            .collect()
    }

    fn at_condvar_wait(&self, state_idx: usize, tid: u32, place: PlaceId) -> bool {
        self.state(state_idx).tokens_at(place).iter().any(|tok| {
            tok.tid == tid && matches!(tok.wait_tag, Some(WaitTag::Condvar { .. }))
        })
    }

    fn contend_sites(&self, state_idx: usize) -> Vec<(u32, PlaceId)> {
        self.state(state_idx)
            .all_tokens()
            .filter_map(|(pid, tok)| {
                matches!(
                    tok.wait_tag,
                    Some(
                        WaitTag::Mutex(_)
                            | WaitTag::RwRead(_)
                            | WaitTag::RwWrite(_)
                            | WaitTag::Semaphore { .. }
                            | WaitTag::ChannelSend { .. }
                            | WaitTag::ChannelRecv(_)
                    )
                )
                .then_some((tok.tid, pid))
            })
            .collect()
    }

    fn at_contend(&self, state_idx: usize, tid: u32, place: PlaceId) -> bool {
        self.state(state_idx).tokens_at(place).iter().any(|tok| {
            tok.tid == tid
                && matches!(
                    tok.wait_tag,
                    Some(
                        WaitTag::Mutex(_)
                            | WaitTag::RwRead(_)
                            | WaitTag::RwWrite(_)
                            | WaitTag::Semaphore { .. }
                            | WaitTag::ChannelSend { .. }
                            | WaitTag::ChannelRecv(_)
                    )
                )
        })
    }

    fn contend_resume_enabled(&self, state_idx: usize, tid: u32, place: PlaceId) -> bool {
        if !self.at_contend(state_idx, tid, place) {
            return false;
        }
        self.enabled_cache[state_idx].iter().any(|(tr_id, tr_tid, _)| {
            *tr_tid == Some(tid)
                && self.net.arcs_at(place).any(|arc| {
                    arc.transition == *tr_id && matches!(arc.direction, crate::net::ArcDir::Input)
                })
        })
    }

    fn double_lock_detail(&self, state_idx: usize) -> Option<(u32, String)> {
        let st = self.state(state_idx);
        for (pid, tok) in st.all_tokens() {
            if let Some(WaitTag::Mutex(r) | WaitTag::RwWrite(r)) = tok.wait_tag
                && tok.held_locks.contains_key(&r)
            {
                let name = self
                    .net
                    .places
                    .iter()
                    .find_map(|p| match &p.kind {
                        crate::net::PlaceClass::Resource(HlnResource::Mutex { id, name } | HlnResource::RwLock { id, name, .. }) if *id == r => Some(name.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| format!("res#{r}"));
                return Some((tok.tid, name));
            }
            for arc in self.net.arcs_at(pid) {
                if !matches!(arc.direction, crate::net::ArcDir::Input) {
                    continue;
                }
                let tr = self.net.transition(arc.transition)?;
                if matches!(
                    tr.kind.kind,
                    HlnTransitionKind::Lock
                        | HlnTransitionKind::LockContend
                        | HlnTransitionKind::WriteLock
                        | HlnTransitionKind::WriteLockContend
                ) && let Some(res_id) = tr.kind.resource_id
                    && tok.held_locks.contains_key(&res_id)
                {
                    let name = tr
                        .kind
                        .resource_name
                        .clone()
                        .unwrap_or_else(|| format!("res#{res_id}"));
                    return Some((tok.tid, name));
                }
                if matches!(
                    tr.kind.kind,
                    HlnTransitionKind::ReadLock | HlnTransitionKind::ReadLockContend
                ) && let Some(res_id) = tr.kind.resource_id
                    && tok.held_locks.get(&res_id) == Some(&LockHoldMode::Exclusive)
                {
                    let name = tr
                        .kind
                        .resource_name
                        .clone()
                        .unwrap_or_else(|| format!("res#{res_id}"));
                    return Some((tok.tid, name));
                }
            }
        }
        None
    }

    fn data_race_detail(&self, state_idx: usize) -> Option<String> {
        let enabled = &self.enabled_cache[state_idx];
        for i in 0..enabled.len() {
            let (t1, Some(tid1), _) = &enabled[i] else {
                continue;
            };
            let tr1 = &self.net.transition(*t1)?.kind;
            if tr1.writes_vars.is_empty() && tr1.reads_vars.is_empty() {
                continue;
            }
            for j in (i + 1)..enabled.len() {
                let (t2, Some(tid2), _) = &enabled[j] else {
                    continue;
                };
                if tid1 == tid2 {
                    continue;
                }
                let tr2 = &self.net.transition(*t2)?.kind;
                for &v in &tr1.writes_vars {
                    if tr2.writes_vars.contains(&v) || tr2.reads_vars.contains(&v) {
                        return Some(
                            self.var_names
                                .get(&v)
                                .cloned()
                                .unwrap_or_else(|| format!("var#{v}")),
                        );
                    }
                }
                for &v in &tr2.writes_vars {
                    if tr1.reads_vars.contains(&v) {
                        return Some(
                            self.var_names
                                .get(&v)
                                .cloned()
                                .unwrap_or_else(|| format!("var#{v}")),
                        );
                    }
                }
            }
        }
        None
    }
}

/// Check temporal bug obligations directly on an [`HlnNet`] reachability graph.
pub fn check_hln_obligations(
    net: &HlnNet,
    graph: &ReachabilityGraph<HlnState>,
    checks: &[BugKind],
) -> ObligationReport {
    let edges: Vec<(usize, usize, usize)> = graph
        .edges
        .iter()
        .enumerate()
        .map(|(tag, &(u, v, _))| (u, v, tag))
        .collect();
    let view = HlnObligationView::new(net, graph);
    check_obligations_graph(
        graph.states.len(),
        graph.initial,
        &edges,
        graph.truncated,
        checks,
        &view,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockWeakOrderView {
        hazard_at: Option<usize>,
    }

    impl ObligationStateView for MockWeakOrderView {
        fn is_deadlock_state(&self, _state_idx: usize) -> bool { false }
        fn all_threads_finished(&self, state_idx: usize) -> bool { state_idx == 1 }
        fn all_locks_restored(&self, _state_idx: usize) -> bool { true }
        fn thread_ids(&self, _state_idx: usize) -> Vec<u32> { vec![0, 1] }
        fn thread_active(&self, state_idx: usize, _tid: u32) -> bool { state_idx == 0 }
        fn condvar_wait_sites(&self, _state_idx: usize) -> Vec<(u32, PlaceId)> { vec![] }
        fn at_condvar_wait(&self, _state_idx: usize, _tid: u32, _place: PlaceId) -> bool { false }
        fn contend_sites(&self, _state_idx: usize) -> Vec<(u32, PlaceId)> { vec![] }
        fn at_contend(&self, _state_idx: usize, _tid: u32, _place: PlaceId) -> bool { false }
        fn double_lock_detail(&self, _state_idx: usize) -> Option<(u32, String)> { None }
        fn data_race_detail(&self, _state_idx: usize) -> Option<String> { None }
        fn weak_ordering_hazard_detail(&self, state_idx: usize) -> Option<String> {
            (self.hazard_at == Some(state_idx))
                .then(|| "atomic flag 'ready' written/read with Relaxed ordering across threads".to_string())
        }
    }

    #[test]
    fn weak_ordering_hazard_obligation_reports_violation() {
        let view = MockWeakOrderView { hazard_at: Some(1) };
        let report = check_obligations_graph(
            2,
            0,
            &[(0, 1, 0)],
            false,
            &[BugKind::WeakOrderingHazard],
            &view,
        );
        assert!(!report.ok);
        assert_eq!(report.violations.len(), 1);
        assert_eq!(report.violations[0].kind, BugKind::WeakOrderingHazard);
        assert!(report.violations[0].message.contains("Relaxed"));
    }
}
