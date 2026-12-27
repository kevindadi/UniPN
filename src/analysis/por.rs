//! Stutter-preserving Partial-Order Reduction (Ample / Stubborn sets).
//!
//! Provides a lightweight, explorer-agnostic Ample-Set selector preserving:
//! - **Deadlocks (C0)**: `ample(s)` is empty iff `enabled(s)` is empty.
//! - **Independence (C1)**: Strict subsets only pick a thread's strictly
//!   thread-local steps (no shared-resource access, no cross-thread enable/disable).
//! - **Invisibility (C2)**: Strict subsets only fire steps invisible to active
//!   CTL/LTL-X atomic propositions.
//! - **Cycle proviso (C3)**: Prevents infinite postponement along cycles. In
//!   DFS, no successor of a strict subset may be on the current search stack;
//!   in BFS, every successor of a strict subset must be fresh (unvisited).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::Hash;

/// Independence & visibility summary for one enabled transition at a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PorActionSig {
    /// Owning thread id, if any (`None` for global/environment steps).
    pub thread: Option<u32>,
    /// True when the action only mutates thread-local state (frame/PC/locals)
    /// and cannot read, write, acquire, release, notify, or spawn shared state.
    pub is_local_only: bool,
    /// True when firing the action can change any atomic proposition observed
    /// by the contract or health obligations.
    pub is_visible: bool,
    /// Optional shared resource identifiers touched by the action.
    pub touched_resources: BTreeSet<u64>,
}

impl PorActionSig {
    pub fn local(thread: u32, is_visible: bool) -> Self {
        Self {
            thread: Some(thread),
            is_local_only: true,
            is_visible,
            touched_resources: BTreeSet::new(),
        }
    }

    pub fn shared(thread: Option<u32>, is_visible: bool, touched_resources: BTreeSet<u64>) -> Self {
        Self {
            thread,
            is_local_only: false,
            is_visible,
            touched_resources,
        }
    }

    /// Conservative syntactic independence check between two concurrent actions.
    pub fn is_independent_of(&self, other: &Self) -> bool {
        let Some(t1) = self.thread else {
            return false;
        };
        let Some(t2) = other.thread else {
            return false;
        };
        if t1 == t2 {
            return false;
        }
        if self.is_local_only || other.is_local_only {
            return true;
        }
        !self.touched_resources.is_empty()
            && !other.touched_resources.is_empty()
            && self.touched_resources.is_disjoint(&other.touched_resources)
    }
}

/// Selected subset of enabled step indices at a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmpleSelection {
    /// Indices into the caller's `enabled` slice.
    pub indices: Vec<usize>,
    /// True when a strict reduction (`indices.len() < enabled.len()`) was applied.
    pub reduced: bool,
}

/// Select an ample subset of `enabled` transitions.
///
/// The caller supplies `cycle_proviso_ok(&candidate_indices)` enforcing
/// condition **C3** (no infinite postponement along cycles — in DFS, no
/// candidate successor is on-stack; in BFS, every candidate successor is
/// unvisited).
pub fn select_ample_indices(
    enabled: &[PorActionSig],
    cycle_proviso_ok: impl Fn(&[usize]) -> bool,
) -> AmpleSelection {
    if enabled.len() <= 1 {
        return AmpleSelection {
            indices: (0..enabled.len()).collect(),
            reduced: false,
        };
    }

    // Group enabled step indices by thread.
    let mut by_thread: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (idx, sig) in enabled.iter().enumerate() {
        if let Some(tid) = sig.thread {
            by_thread.entry(tid).or_default().push(idx);
        }
    }

    // Prefer deterministic smallest ample set belonging to a single thread whose
    // steps are strictly local-only and invisible (guarantees C1 + C2).
    let mut candidates: Vec<Vec<usize>> = by_thread
        .into_values()
        .filter(|idxs| {
            !idxs.is_empty()
                && idxs.len() < enabled.len()
                && idxs
                    .iter()
                    .all(|&i| enabled[i].is_local_only && !enabled[i].is_visible)
        })
        .collect();
    candidates.sort_by_key(|idxs| (idxs.len(), idxs[0]));

    for idxs in candidates {
        if cycle_proviso_ok(&idxs) {
            return AmpleSelection {
                indices: idxs,
                reduced: true,
            };
        }
    }

    AmpleSelection {
        indices: (0..enabled.len()).collect(),
        reduced: false,
    }
}

/// Minimal transition-system trait for standalone POR graph exploration & tests.
pub trait PorSystem {
    type State: Clone + Eq + Hash;
    type Label: Clone;

    fn initial(&self) -> Self::State;
    fn enabled(&self, state: &Self::State) -> Vec<(Self::Label, PorActionSig, Self::State)>;
}

/// Result of standalone POR BFS exploration.
#[derive(Clone, Debug)]
pub struct PorGraph<S, L> {
    pub states: Vec<S>,
    pub edges: Vec<(usize, usize, L)>,
    pub deadlocks: Vec<usize>,
    pub truncated: bool,
}

/// Explore a [`PorSystem`] using Ample-Set Partial-Order Reduction (or full
/// expansion when `enable_por == false`).
pub fn explore_por<P: PorSystem>(
    system: &P,
    max_states: usize,
    enable_por: bool,
) -> PorGraph<P::State, P::Label> {
    if max_states == 0 {
        return PorGraph {
            states: Vec::new(),
            edges: Vec::new(),
            deadlocks: Vec::new(),
            truncated: true,
        };
    }

    let init = system.initial();
    let mut states = vec![init.clone()];
    let mut seen: HashMap<P::State, usize> = HashMap::new();
    seen.insert(init, 0);
    let mut edges = Vec::new();
    let mut deadlocks = Vec::new();
    let mut queue = VecDeque::from([0usize]);
    let mut truncated = false;

    while let Some(idx) = queue.pop_front() {
        if states.len() >= max_states {
            truncated = true;
            break;
        }
        let state = states[idx].clone();
        let enabled = system.enabled(&state);
        if enabled.is_empty() {
            deadlocks.push(idx);
            continue;
        }

        let selected_indices: Vec<usize> = if enable_por {
            let sigs: Vec<PorActionSig> = enabled.iter().map(|(_, sig, _)| sig.clone()).collect();
            select_ample_indices(&sigs, |cand| {
                // C3 (BFS): every candidate successor must be unvisited (`!seen`).
                cand.iter().all(|&i| !seen.contains_key(&enabled[i].2))
            })
            .indices
        } else {
            (0..enabled.len()).collect()
        };

        for step_idx in selected_indices {
            let (label, _, next) = enabled[step_idx].clone();
            if let Some(&target) = seen.get(&next) {
                edges.push((idx, target, label));
            } else if states.len() >= max_states {
                truncated = true;
            } else {
                let target = states.len();
                seen.insert(next.clone(), target);
                states.push(next);
                edges.push((idx, target, label));
                queue.push_back(target);
            }
        }
    }

    PorGraph {
        states,
        edges,
        deadlocks,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::temporal::{LtlFormula, check_ltl_graph};

    /// Benchmark system: `n_threads` threads each perform `local_steps`
    /// thread-local increments, then acquire a global lock (`shared == 0 -> 1`),
    /// update `completed += 1`, and release `shared = 0`.
    #[derive(Clone)]
    struct MultiThreadBench {
        n_threads: usize,
        local_steps: usize,
        spin_thread0: bool,
    }

    #[derive(Clone, PartialEq, Eq, Hash, Debug)]
    struct BenchState {
        pcs: Vec<usize>,
        lock_held: bool,
        completed: usize,
    }

    impl PorSystem for MultiThreadBench {
        type State = BenchState;
        type Label = usize;

        fn initial(&self) -> Self::State {
            BenchState {
                pcs: vec![0; self.n_threads],
                lock_held: false,
                completed: 0,
            }
        }

        fn enabled(&self, s: &Self::State) -> Vec<(Self::Label, PorActionSig, Self::State)> {
            let mut out = Vec::new();
            for tid in 0..self.n_threads {
                let pc = s.pcs[tid];
                if self.spin_thread0 && tid == 0 && pc == 0 {
                    // Self-looping invisible local spin on thread 0 to test Cycle Proviso C3.
                    out.push((0, PorActionSig::local(0, false), s.clone()));
                    continue;
                }
                if pc < self.local_steps {
                    let mut next = s.clone();
                    next.pcs[tid] += 1;
                    out.push((tid, PorActionSig::local(tid as u32, false), next));
                } else if pc == self.local_steps {
                    if !s.lock_held {
                        let mut next = s.clone();
                        next.lock_held = true;
                        next.pcs[tid] += 1;
                        out.push((
                            tid,
                            PorActionSig::shared(Some(tid as u32), false, BTreeSet::from([1])),
                            next,
                        ));
                    }
                } else if pc == self.local_steps + 1 {
                    let mut next = s.clone();
                    next.lock_held = false;
                    next.completed += 1;
                    next.pcs[tid] += 1;
                    out.push((
                        tid,
                        PorActionSig::shared(Some(tid as u32), true, BTreeSet::from([1, 2])),
                        next,
                    ));
                }
            }
            out
        }
    }

    #[test]
    fn por_drastically_reduces_interleavings_and_preserves_ltl_x() {
        let sys = MultiThreadBench {
            n_threads: 4,
            local_steps: 4,
            spin_thread0: false,
        };
        let full = explore_por(&sys, 200_000, false);
        let reduced = explore_por(&sys, 200_000, true);

        assert!(!full.truncated);
        assert!(!reduced.truncated);
        assert!(
            reduced.states.len() * 5 < full.states.len(),
            "expected >5x reduction, got full={} reduced={}",
            full.states.len(),
            reduced.states.len()
        );
        // Terminal completion state is still reached, and no spurious deadlocks exist.
        assert_eq!(full.deadlocks.len(), reduced.deadlocks.len());
        assert!(reduced.states.iter().any(|s| s.completed == 4));

        // LTL-X check: F(all_completed) preserves verdict identically under POR.
        let ltl = LtlFormula::Eventually {
            arg: Box::new(LtlFormula::Atom { atom: 0usize }),
        };
        let check = |g: &PorGraph<BenchState, usize>| {
            let edges: Vec<(usize, usize, usize)> =
                g.edges.iter().enumerate().map(|(tag, &(u, v, _))| (u, v, tag)).collect();
            check_ltl_graph(
                g.states.len(),
                0,
                &edges,
                &ltl,
                &[],
                |s, _| g.states[s].completed == 4,
                |_| "all_completed".into(),
            )
            .satisfied
        };
        assert_eq!(check(&full), check(&reduced));
        assert!(check(&reduced));
    }

    #[test]
    fn cycle_proviso_c3_prevents_spin_loop_starvation() {
        let sys = MultiThreadBench {
            n_threads: 2,
            local_steps: 1,
            spin_thread0: true,
        };
        let reduced = explore_por(&sys, 1000, true);
        // Thread 0 spins in place (`s.clone()` is already in `seen`), so C3 must
        // fall back to full enabled set and let Thread 1 finish `completed == 1`.
        assert!(
            reduced.states.iter().any(|s| s.completed == 1),
            "Cycle Proviso C3 failed: Thread 1 was starved by Thread 0's local spin"
        );
    }

    #[test]
    fn bfs_cycle_proviso_rejects_partial_seen_candidate_preserving_ltl_x() {
        struct PartialSeenSys;
        impl PorSystem for PartialSeenSys {
            type State = (u8, u8);
            type Label = u8;

            fn initial(&self) -> Self::State {
                (0, 0)
            }

            fn enabled(&self, &(pc0, pc1): &Self::State) -> Vec<(u8, PorActionSig, (u8, u8))> {
                let mut out = Vec::new();
                match pc0 {
                    0 => out.push((0, PorActionSig::local(0, false), (1, pc1))),
                    1 => {
                        // One transition revisits (0, pc1) (already seen), the other advances to (2, pc1).
                        out.push((1, PorActionSig::local(0, false), (0, pc1)));
                        out.push((2, PorActionSig::local(0, false), (2, pc1)));
                    }
                    2 => out.push((3, PorActionSig::local(0, true), (3, pc1))),
                    _ => {}
                }
                if pc1 == 0 {
                    out.push((4, PorActionSig::local(1, true), (pc0, 1)));
                }
                out
            }
        }

        let full = explore_por(&PartialSeenSys, 100, false);
        let reduced = explore_por(&PartialSeenSys, 100, true);
        assert!(!full.truncated);
        assert!(!reduced.truncated);

        // LTL-X: F(q) -> F(a) where q := (pc1 == 1) and a := (pc0 == 3).
        // Because Thread 0 can cycle 0 <-> 1 after Thread 1 sets pc1 = 1, the formula is FALSE.
        let prop = LtlFormula::Implies {
            lhs: Box::new(LtlFormula::Eventually {
                arg: Box::new(LtlFormula::Atom { atom: "q" }),
            }),
            rhs: Box::new(LtlFormula::Eventually {
                arg: Box::new(LtlFormula::Atom { atom: "a" }),
            }),
        };
        let eval_on = |g: &PorGraph<(u8, u8), u8>| {
            let edges: Vec<(usize, usize, usize)> = g
                .edges
                .iter()
                .enumerate()
                .map(|(tag, &(u, v, _))| (u, v, tag))
                .collect();
            check_ltl_graph(
                g.states.len(),
                0,
                &edges,
                &prop,
                &[],
                |s, atom| match *atom {
                    "q" => g.states[s].1 == 1,
                    "a" => g.states[s].0 == 3,
                    _ => false,
                },
                |atom| (*atom).to_string(),
            )
            .satisfied
        };
        assert!(!eval_on(&full));
        assert!(!eval_on(&reduced));
    }

    #[test]
    fn explore_por_max_states_zero_returns_empty_truncated() {
        let sys = MultiThreadBench {
            n_threads: 2,
            local_steps: 1,
            spin_thread0: false,
        };
        let graph = explore_por(&sys, 0, true);
        assert!(graph.states.is_empty());
        assert!(graph.edges.is_empty());
        assert!(graph.deadlocks.is_empty());
        assert!(graph.truncated);
    }
}
