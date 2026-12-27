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

use std::collections::{BTreeSet, HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::analysis::temporal::{
    CtlFormula, FairnessConstraint, LassoTrace, LtlFormula, check_ctl_graph, check_ltl_graph,
};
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

/// Abstract snapshot interface decoupling obligation checking from concrete
/// state representations and external engines.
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
    /// Thread that executed the transition labeled by `edge_tag`, if known.
    ///
    /// Used to construct sound weak thread-scheduling fairness (`Justice`)
    /// for [`BugKind::WakeStarvation`] and [`BugKind::AcquireStarvation`].
    /// Defaults to `None` (unattributed edges).
    fn edge_thread(&self, _edge_tag: usize) -> Option<u32> {
        None
    }
    /// Whether thread `tid` has at least one enabled transition in `state_idx`.
    ///
    /// When `None` (the default), runnability is inferred from whether
    /// `state_idx` has an outgoing edge attributed to `tid` via
    /// [`ObligationStateView::edge_thread`].
    fn thread_runnable(&self, _state_idx: usize, _tid: u32) -> Option<bool> {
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
    ThreadFairProgress(u32),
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
            Self::ThreadFairProgress(t) => format!("fair_progress(t{t})"),
        }
    }
}

struct FairExpandedGraph {
    orig_of: Vec<usize>,
    last_tid_of: Vec<Option<u32>>,
    edges: Vec<(usize, usize, usize)>,
    runnable_from_edges: Vec<BTreeSet<u32>>,
}

fn build_fair_expanded_graph<V: ObligationStateView>(
    num_states: usize,
    initial: usize,
    edges: &[(usize, usize, usize)],
    view: &V,
) -> FairExpandedGraph {
    let mut orig_adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); num_states];
    let mut runnable_from_edges: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); num_states];
    for &(u, v, tag) in edges {
        if u < num_states && v < num_states {
            orig_adj[u].push((v, tag));
            if let Some(tid) = view.edge_thread(tag) {
                runnable_from_edges[u].insert(tid);
            }
        }
    }

    let mut orig_of = Vec::new();
    let mut last_tid_of = Vec::new();
    let mut exp_edges = Vec::new();
    let mut seen: HashMap<(usize, Option<u32>), usize> = HashMap::new();
    let mut queue = VecDeque::new();

    if num_states > 0 && initial < num_states {
        seen.insert((initial, None), 0);
        orig_of.push(initial);
        last_tid_of.push(None);
        queue.push_back(0usize);

        while let Some(u_exp) = queue.pop_front() {
            let u_orig = orig_of[u_exp];
            for &(v_orig, tag) in &orig_adj[u_orig] {
                let stepped = view.edge_thread(tag);
                let key = (v_orig, stepped);
                let v_exp = if let Some(&idx) = seen.get(&key) {
                    idx
                } else {
                    let idx = orig_of.len();
                    seen.insert(key, idx);
                    orig_of.push(v_orig);
                    last_tid_of.push(stepped);
                    queue.push_back(idx);
                    idx
                };
                exp_edges.push((u_exp, v_exp, tag));
            }
        }
    }

    FairExpandedGraph {
        orig_of,
        last_tid_of,
        edges: exp_edges,
        runnable_from_edges,
    }
}

fn project_lasso_trace(mut trace: LassoTrace, orig_of: &[usize]) -> LassoTrace {
    for s in &mut trace.prefix_states {
        if let Some(&orig) = orig_of.get(*s) {
            *s = orig;
        }
    }
    for s in &mut trace.cycle_states {
        if let Some(&orig) = orig_of.get(*s) {
            *s = orig;
        }
    }
    trace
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
            ObsPred::ThreadFairProgress(_) => false,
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
    for &(u, v, tag) in edges {
        if u < num_states
            && v < num_states
            && let Some(tid) = view.edge_thread(tag)
        {
            all_tids.insert(tid);
        }
    }

    let has_thread_attribution = edges.is_empty()
        || edges
            .iter()
            .any(|&(u, v, tag)| u < num_states && v < num_states && view.edge_thread(tag).is_some());

    let needs_fair_graph = num_states > 0
        && initial < num_states
        && has_thread_attribution
        && active_checks.iter().any(|k| {
            (*k == BugKind::WakeStarvation && !cv_sites.is_empty())
                || (*k == BugKind::AcquireStarvation && !ct_sites.is_empty())
        });
    let fair_graph =
        needs_fair_graph.then(|| build_fair_expanded_graph(num_states, initial, edges, view));
    let mut fairness_inconclusive = false;

    let fairness: Vec<FairnessConstraint<ObsPred>> = all_tids
        .iter()
        .map(|&t| FairnessConstraint::Justice {
            atom: ObsPred::ThreadFairProgress(t),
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
                if cv_sites.is_empty() {
                    continue;
                }
                if !has_thread_attribution {
                    fairness_inconclusive = true;
                    continue;
                }
                let Some(fg) = fair_graph.as_ref() else {
                    continue;
                };
                let eval_fair = |exp_s: usize, atom: &ObsPred| -> bool {
                    let orig = fg.orig_of[exp_s];
                    match atom {
                        ObsPred::ThreadFairProgress(t) => {
                            let runnable = view
                                .thread_runnable(orig, *t)
                                .unwrap_or_else(|| fg.runnable_from_edges[orig].contains(t));
                            !runnable || fg.last_tid_of[exp_s] == Some(*t)
                        }
                        _ => eval_atom(orig, atom),
                    }
                };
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
                        fg.orig_of.len(),
                        0,
                        &fg.edges,
                        &f,
                        &fairness,
                        eval_fair,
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
                            trace: res.trace.map(|t| project_lasso_trace(t, &fg.orig_of)),
                        });
                    }
                }
            }
            BugKind::AcquireStarvation => {
                if ct_sites.is_empty() {
                    continue;
                }
                if !has_thread_attribution {
                    fairness_inconclusive = true;
                    continue;
                }
                let Some(fg) = fair_graph.as_ref() else {
                    continue;
                };
                let eval_fair = |exp_s: usize, atom: &ObsPred| -> bool {
                    let orig = fg.orig_of[exp_s];
                    match atom {
                        ObsPred::ThreadFairProgress(t) => {
                            let runnable = view
                                .thread_runnable(orig, *t)
                                .unwrap_or_else(|| fg.runnable_from_edges[orig].contains(t));
                            !runnable || fg.last_tid_of[exp_s] == Some(*t)
                        }
                        _ => eval_atom(orig, atom),
                    }
                };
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
                        fg.orig_of.len(),
                        0,
                        &fg.edges,
                        &f,
                        &acq_fairness,
                        eval_fair,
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
                            trace: res.trace.map(|t| project_lasso_trace(t, &fg.orig_of)),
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
        ok: violations.is_empty() && !truncated && !fairness_inconclusive,
        inconclusive: violations.is_empty() && (truncated || fairness_inconclusive),
        checks_run: active_checks,
        violations,
    }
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

    struct MockFairWakeView {
        attributed: bool,
    }

    impl ObligationStateView for MockFairWakeView {
        fn is_deadlock_state(&self, _state_idx: usize) -> bool { false }
        fn all_threads_finished(&self, state_idx: usize) -> bool { state_idx == 1 }
        fn all_locks_restored(&self, _state_idx: usize) -> bool { true }
        fn thread_ids(&self, _state_idx: usize) -> Vec<u32> { vec![0, 1, 2] }
        fn thread_active(&self, state_idx: usize, _tid: u32) -> bool { state_idx == 0 }
        fn condvar_wait_sites(&self, state_idx: usize) -> Vec<(u32, PlaceId)> {
            if state_idx == 0 { vec![(0, PlaceId(1))] } else { vec![] }
        }
        fn at_condvar_wait(&self, state_idx: usize, tid: u32, place: PlaceId) -> bool {
            state_idx == 0 && tid == 0 && place == PlaceId(1)
        }
        fn contend_sites(&self, _state_idx: usize) -> Vec<(u32, PlaceId)> { vec![] }
        fn at_contend(&self, _state_idx: usize, _tid: u32, _place: PlaceId) -> bool { false }
        fn double_lock_detail(&self, _state_idx: usize) -> Option<(u32, String)> { None }
        fn data_race_detail(&self, _state_idx: usize) -> Option<String> { None }
        fn edge_thread(&self, edge_tag: usize) -> Option<u32> {
            if !self.attributed {
                return None;
            }
            match edge_tag {
                10 => Some(2),
                20 => Some(1),
                _ => None,
            }
        }
    }

    #[test]
    fn fair_wake_starvation_excludes_unfair_spin_and_catches_real_starvation() {
        let attributed_view = MockFairWakeView { attributed: true };
        // Case 1: t2 spins at s0 (tag 10), but t1 can wake t0 (s0 -> s1, tag 20).
        // Under weak fairness, t2's unfair spin cycle is excluded.
        let ok_report = check_obligations_graph(
            2,
            0,
            &[(0, 0, 10), (0, 1, 20)],
            false,
            &[BugKind::WakeStarvation],
            &attributed_view,
        );
        assert!(ok_report.ok);
        assert!(!ok_report.inconclusive);
        assert!(ok_report.violations.is_empty());

        // Case 2: Only t2 spins at s0 (no wake edge from t1), so t0 genuinely starves.
        let starve_report = check_obligations_graph(
            2,
            0,
            &[(0, 0, 10)],
            false,
            &[BugKind::WakeStarvation],
            &attributed_view,
        );
        assert!(!starve_report.ok);
        assert!(!starve_report.inconclusive);
        assert_eq!(starve_report.violations.len(), 1);
        assert_eq!(starve_report.violations[0].kind, BugKind::WakeStarvation);
        let trace = starve_report.violations[0].trace.as_ref().expect("trace");
        assert!(trace.cycle_states.contains(&0));
        assert!(trace.cycle_edges.contains(&10));

        // Case 3: Unattributed edges cannot evaluate weak fairness soundly.
        let unattributed_view = MockFairWakeView { attributed: false };
        let inc_report = check_obligations_graph(
            2,
            0,
            &[(0, 0, 10), (0, 1, 20)],
            false,
            &[BugKind::WakeStarvation],
            &unattributed_view,
        );
        assert!(!inc_report.ok);
        assert!(inc_report.inconclusive);
        assert!(inc_report.violations.is_empty());
    }
}
