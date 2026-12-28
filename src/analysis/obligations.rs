//! Domain-agnostic temporal-logic obligation checking with optional actor
//! fairness attribution.
//!
//! Callers define their own obligation identifier type `K`, atomic proposition
//! type `A`, and (optionally) a [`FairnessAttribution`] oracle for weak-fair
//! (`Justice`) and strong-fair (`Compassion`) LTL verification. No concurrency-
//! or domain-specific predicates are hardcoded in this module.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::hash::Hash;

use serde::{Deserialize, Serialize};

use crate::analysis::graph::StateGraph;
use crate::analysis::temporal::{
    CtlFormula, FairnessConstraint, LassoTrace, LtlFormula, check_ctl_graph, check_ltl_graph,
};
use crate::analysis::ActionTransition;

/// A single domain-defined temporal verification obligation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ObligationSpec<K, A> {
    /// Branching-time CTL obligation.
    Ctl {
        kind: K,
        label: String,
        formula: CtlFormula<A>,
    },
    /// Unconditional linear-time LTL obligation.
    Ltl {
        kind: K,
        label: String,
        formula: LtlFormula<A>,
    },
    /// Fair linear-time LTL obligation checked under weak fairness (`Justice`)
    /// derived from [`FairnessAttribution`], plus optional extra constraints
    /// (such as [`FairnessConstraint::Compassion`]).
    FairLtl {
        kind: K,
        label: String,
        formula: LtlFormula<A>,
        extra_fairness: Vec<FairnessConstraint<A>>,
    },
}

/// Optional actor-fairness attribution over a finite transition graph.
///
/// Enables weak scheduling fairness (`Justice`) for [`ObligationSpec::FairLtl`]
/// without baking thread, process, or scheduler concepts into UniPN.
pub trait FairnessAttribution {
    type Actor: Clone + Ord + Hash;

    /// Actors observed at `state_idx`.
    fn actors_at(&self, _state_idx: usize) -> Vec<Self::Actor> {
        Vec::new()
    }

    /// Actor responsible for executing the edge labeled `edge_tag`, if known.
    fn edge_actor(&self, _edge_tag: usize) -> Option<Self::Actor> {
        None
    }

    /// Whether `actor` is enabled/runnable at `state_idx`.
    ///
    /// Returning `None` infers runnability from outgoing edges attributed via
    /// [`FairnessAttribution::edge_actor`].
    fn actor_runnable(&self, _state_idx: usize, _actor: &Self::Actor) -> Option<bool> {
        None
    }
}

/// Empty [`FairnessAttribution`] oracle for graphs without actor metadata.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoFairnessAttribution;

impl FairnessAttribution for NoFairnessAttribution {
    type Actor = u32;
}

/// A detected violation of one [`ObligationSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationViolation<K> {
    pub kind: K,
    pub label: String,
    pub trace: Option<LassoTrace>,
}

/// Aggregate result of checking a batch of [`ObligationSpec`] obligations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObligationReport<K> {
    pub ok: bool,
    pub inconclusive: bool,
    pub checked: usize,
    pub violations: Vec<ObligationViolation<K>>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum FairAtom<A, Act> {
    User(A),
    ActorFairProgress(Act),
}

struct FairExpandedGraph<Act> {
    orig_of: Vec<usize>,
    last_actor_of: Vec<Option<Act>>,
    edges: Vec<(usize, usize, usize)>,
    runnable_from_edges: Vec<BTreeSet<Act>>,
}

fn build_fair_expanded_graph<F: FairnessAttribution>(
    num_states: usize,
    initial: usize,
    edges: &[(usize, usize, usize)],
    attribution: &F,
) -> FairExpandedGraph<F::Actor> {
    let mut orig_adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); num_states];
    let mut runnable_from_edges: Vec<BTreeSet<F::Actor>> = vec![BTreeSet::new(); num_states];
    for &(u, v, tag) in edges {
        if u < num_states && v < num_states {
            orig_adj[u].push((v, tag));
            if let Some(actor) = attribution.edge_actor(tag) {
                runnable_from_edges[u].insert(actor);
            }
        }
    }

    let mut orig_of = Vec::new();
    let mut last_actor_of = Vec::new();
    let mut exp_edges = Vec::new();
    let mut seen: HashMap<(usize, Option<F::Actor>), usize> = HashMap::new();
    let mut queue = VecDeque::new();

    if num_states > 0 && initial < num_states {
        seen.insert((initial, None), 0);
        orig_of.push(initial);
        last_actor_of.push(None);
        queue.push_back(0usize);

        while let Some(u_exp) = queue.pop_front() {
            let u_orig = orig_of[u_exp];
            for &(v_orig, tag) in &orig_adj[u_orig] {
                let stepped = attribution.edge_actor(tag);
                let key = (v_orig, stepped.clone());
                let v_exp = if let Some(&idx) = seen.get(&key) {
                    idx
                } else {
                    let idx = orig_of.len();
                    seen.insert(key, idx);
                    orig_of.push(v_orig);
                    last_actor_of.push(stepped);
                    queue.push_back(idx);
                    idx
                };
                exp_edges.push((u_exp, v_exp, tag));
            }
        }
    }

    FairExpandedGraph {
        orig_of,
        last_actor_of,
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

fn lift_ltl<A: Clone, Act>(formula: &LtlFormula<A>) -> LtlFormula<FairAtom<A, Act>> {
    match formula {
        LtlFormula::True => LtlFormula::True,
        LtlFormula::False => LtlFormula::False,
        LtlFormula::Atom { atom } => LtlFormula::Atom {
            atom: FairAtom::User(atom.clone()),
        },
        LtlFormula::Not { arg } => LtlFormula::Not {
            arg: Box::new(lift_ltl(arg)),
        },
        LtlFormula::And { args } => LtlFormula::And {
            args: args.iter().map(lift_ltl).collect(),
        },
        LtlFormula::Or { args } => LtlFormula::Or {
            args: args.iter().map(lift_ltl).collect(),
        },
        LtlFormula::Implies { lhs, rhs } => LtlFormula::Implies {
            lhs: Box::new(lift_ltl(lhs)),
            rhs: Box::new(lift_ltl(rhs)),
        },
        LtlFormula::Next { arg } => LtlFormula::Next {
            arg: Box::new(lift_ltl(arg)),
        },
        LtlFormula::Eventually { arg } => LtlFormula::Eventually {
            arg: Box::new(lift_ltl(arg)),
        },
        LtlFormula::Always { arg } => LtlFormula::Always {
            arg: Box::new(lift_ltl(arg)),
        },
        LtlFormula::Until { lhs, rhs } => LtlFormula::Until {
            lhs: Box::new(lift_ltl(lhs)),
            rhs: Box::new(lift_ltl(rhs)),
        },
        LtlFormula::Release { lhs, rhs } => LtlFormula::Release {
            lhs: Box::new(lift_ltl(lhs)),
            rhs: Box::new(lift_ltl(rhs)),
        },
    }
}

fn lift_fairness_expr<A: Clone, Act>(
    expr: &crate::analysis::temporal::FairnessExpr<A>,
) -> crate::analysis::temporal::FairnessExpr<FairAtom<A, Act>> {
    use crate::analysis::temporal::FairnessExpr;
    match expr {
        FairnessExpr::True => FairnessExpr::True,
        FairnessExpr::False => FairnessExpr::False,
        FairnessExpr::Atom { atom } => FairnessExpr::Atom {
            atom: FairAtom::User(atom.clone()),
        },
        FairnessExpr::Not { arg } => FairnessExpr::Not {
            arg: Box::new(lift_fairness_expr(arg)),
        },
        FairnessExpr::And { args } => FairnessExpr::And {
            args: args.iter().map(lift_fairness_expr).collect(),
        },
        FairnessExpr::Or { args } => FairnessExpr::Or {
            args: args.iter().map(lift_fairness_expr).collect(),
        },
    }
}

fn lift_fairness<A: Clone, Act>(
    constraint: &FairnessConstraint<A>,
) -> FairnessConstraint<FairAtom<A, Act>> {
    match constraint {
        FairnessConstraint::Justice { atom } => FairnessConstraint::Justice {
            atom: FairAtom::User(atom.clone()),
        },
        FairnessConstraint::Compassion { enabled, taken } => FairnessConstraint::Compassion {
            enabled: FairAtom::User(enabled.clone()),
            taken: FairAtom::User(taken.clone()),
        },
        FairnessConstraint::JusticeExpr { expr } => FairnessConstraint::JusticeExpr {
            expr: lift_fairness_expr(expr),
        },
        FairnessConstraint::CompassionExpr { enabled, taken } => {
            FairnessConstraint::CompassionExpr {
                enabled: lift_fairness_expr(enabled),
                taken: lift_fairness_expr(taken),
            }
        }
    }
}

/// Evaluate generic temporal obligations over a raw Kripke graph with optional
/// [`FairnessAttribution`].
#[allow(clippy::too_many_arguments)]
pub fn check_obligations_graph<K, A, F>(
    num_states: usize,
    initial: usize,
    edges: &[(usize, usize, usize)],
    truncated: bool,
    obligations: &[ObligationSpec<K, A>],
    eval_atom: impl Fn(usize, &A) -> bool,
    fmt_atom: impl Fn(&A) -> String,
    attribution: &F,
) -> ObligationReport<K>
where
    K: Clone,
    A: Clone + Eq + Hash,
    F: FairnessAttribution,
{
    let mut violations = Vec::new();
    let mut fairness_inconclusive = false;

    let has_actor_attribution = edges.is_empty()
        || edges.iter().any(|&(u, v, tag)| {
            u < num_states && v < num_states && attribution.edge_actor(tag).is_some()
        });
    let has_fair_ltl = obligations
        .iter()
        .any(|ob| matches!(ob, ObligationSpec::FairLtl { .. }));

    let (all_actors, fair_graph) = if has_fair_ltl && has_actor_attribution && num_states > 0 && initial < num_states {
        let mut actors = BTreeSet::new();
        for s in 0..num_states {
            actors.extend(attribution.actors_at(s));
        }
        for &(u, v, tag) in edges {
            if u < num_states
                && v < num_states
                && let Some(actor) = attribution.edge_actor(tag)
            {
                actors.insert(actor);
            }
        }
        (
            actors,
            Some(build_fair_expanded_graph(num_states, initial, edges, attribution)),
        )
    } else {
        (BTreeSet::new(), None)
    };

    for ob in obligations {
        match ob {
            ObligationSpec::Ctl {
                kind,
                label,
                formula,
            } => {
                let res =
                    check_ctl_graph(num_states, initial, edges, formula, &eval_atom, &fmt_atom);
                if !res.satisfied {
                    violations.push(ObligationViolation {
                        kind: kind.clone(),
                        label: label.clone(),
                        trace: res.trace,
                    });
                }
            }
            ObligationSpec::Ltl {
                kind,
                label,
                formula,
            } => {
                let res = check_ltl_graph(
                    num_states,
                    initial,
                    edges,
                    formula,
                    &[],
                    &eval_atom,
                    &fmt_atom,
                );
                if !res.satisfied {
                    violations.push(ObligationViolation {
                        kind: kind.clone(),
                        label: label.clone(),
                        trace: res.trace,
                    });
                }
            }
            ObligationSpec::FairLtl {
                kind,
                label,
                formula,
                extra_fairness,
            } => {
                if !has_actor_attribution {
                    fairness_inconclusive = true;
                    continue;
                }
                let Some(fg) = fair_graph.as_ref() else {
                    continue;
                };
                let mut fairness: Vec<FairnessConstraint<FairAtom<A, F::Actor>>> = all_actors
                    .iter()
                    .map(|act| FairnessConstraint::Justice {
                        atom: FairAtom::ActorFairProgress(act.clone()),
                    })
                    .collect();
                fairness.extend(extra_fairness.iter().map(lift_fairness));
                let lifted_formula = lift_ltl(formula);

                let eval_fair = |exp_s: usize, atom: &FairAtom<A, F::Actor>| -> bool {
                    let orig = fg.orig_of[exp_s];
                    match atom {
                        FairAtom::User(u) => eval_atom(orig, u),
                        FairAtom::ActorFairProgress(act) => {
                            let runnable = attribution
                                .actor_runnable(orig, act)
                                .unwrap_or_else(|| fg.runnable_from_edges[orig].contains(act));
                            !runnable || fg.last_actor_of[exp_s].as_ref() == Some(act)
                        }
                    }
                };
                let fmt_fair = |atom: &FairAtom<A, F::Actor>| match atom {
                    FairAtom::User(u) => fmt_atom(u),
                    FairAtom::ActorFairProgress(_) => "fair_progress".to_string(),
                };
                let res = check_ltl_graph(
                    fg.orig_of.len(),
                    0,
                    &fg.edges,
                    &lifted_formula,
                    &fairness,
                    eval_fair,
                    fmt_fair,
                );
                if !res.satisfied {
                    violations.push(ObligationViolation {
                        kind: kind.clone(),
                        label: label.clone(),
                        trace: res.trace.map(|t| project_lasso_trace(t, &fg.orig_of)),
                    });
                }
            }
        }
    }

    ObligationReport {
        ok: violations.is_empty() && !truncated && !fairness_inconclusive,
        inconclusive: violations.is_empty() && (truncated || fairness_inconclusive),
        checked: obligations.len(),
        violations,
    }
}

/// Evaluate generic temporal obligations directly over any [`StateGraph`]
/// whose actions implement [`ActionTransition`].
#[allow(clippy::too_many_arguments)]
pub fn check_obligations<G, K, A, F>(
    graph: &G,
    obligations: &[ObligationSpec<K, A>],
    eval_atom: impl Fn(&G::State, &A) -> bool,
    fmt_atom: impl Fn(&A) -> String,
    attribution: &F,
) -> ObligationReport<K>
where
    G: StateGraph,
    G::Action: ActionTransition,
    K: Clone,
    A: Clone + Eq + Hash,
    F: FairnessAttribution,
{
    let edges = graph.transition_edges();
    check_obligations_graph(
        graph.state_count(),
        graph.initial_state(),
        &edges,
        graph.is_truncated(),
        obligations,
        |s, atom| graph.state(s).is_some_and(|st| eval_atom(st, atom)),
        fmt_atom,
        attribution,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ActorMap;

    impl FairnessAttribution for ActorMap {
        type Actor = u32;

        fn actors_at(&self, _state_idx: usize) -> Vec<u32> {
            vec![0, 1, 2]
        }

        fn edge_actor(&self, edge_tag: usize) -> Option<u32> {
            match edge_tag {
                10 => Some(2),
                20 => Some(1),
                _ => None,
            }
        }
    }

    #[test]
    fn generic_ctl_ltl_and_fair_ltl_obligations() {
        let obligations = vec![
            ObligationSpec::Ctl {
                kind: "safety",
                label: "AG(!bad)".into(),
                formula: CtlFormula::Ag {
                    arg: Box::new(CtlFormula::Not {
                        arg: Box::new(CtlFormula::Atom { atom: "bad" }),
                    }),
                },
            },
            ObligationSpec::Ltl {
                kind: "reach_done",
                label: "F(done)".into(),
                formula: LtlFormula::Eventually {
                    arg: Box::new(LtlFormula::Atom { atom: "done" }),
                },
            },
        ];
        let ok = check_obligations_graph(
            2,
            0,
            &[(0, 1, 0), (1, 1, 1)],
            false,
            &obligations,
            |s, a| *a == "done" && s == 1,
            |a| (*a).to_string(),
            &NoFairnessAttribution,
        );
        assert!(ok.ok);
        assert_eq!(ok.checked, 2);

        // Fair-LTL excludes unfair spin cycle when another actor can progress.
        let fair_ob = vec![ObligationSpec::FairLtl {
            kind: "progress",
            label: "Fair => G(wait -> F(!wait))".into(),
            formula: LtlFormula::Always {
                arg: Box::new(LtlFormula::Implies {
                    lhs: Box::new(LtlFormula::Atom { atom: "wait" }),
                    rhs: Box::new(LtlFormula::Eventually {
                        arg: Box::new(LtlFormula::Not {
                            arg: Box::new(LtlFormula::Atom { atom: "wait" }),
                        }),
                    }),
                }),
            },
            extra_fairness: Vec::new(),
        }];
        let fair_ok = check_obligations_graph(
            2,
            0,
            &[(0, 0, 10), (0, 1, 20)],
            false,
            &fair_ob,
            |s, a| *a == "wait" && s == 0,
            |a| (*a).to_string(),
            &ActorMap,
        );
        assert!(fair_ok.ok);
        assert!(!fair_ok.inconclusive);

        // Genuine starvation is caught with projected trace.
        let starve = check_obligations_graph(
            2,
            0,
            &[(0, 0, 10)],
            false,
            &fair_ob,
            |s, a| *a == "wait" && s == 0,
            |a| (*a).to_string(),
            &ActorMap,
        );
        assert!(!starve.ok);
        assert_eq!(starve.violations.len(), 1);
        assert_eq!(starve.violations[0].kind, "progress");
        let trace = starve.violations[0].trace.as_ref().unwrap();
        assert!(trace.cycle_states.contains(&0));
        assert!(trace.cycle_edges.contains(&10));

        // Missing attribution reports inconclusive.
        let unattributed = check_obligations_graph(
            2,
            0,
            &[(0, 0, 10)],
            false,
            &fair_ob,
            |s, a| *a == "wait" && s == 0,
            |a| (*a).to_string(),
            &NoFairnessAttribution,
        );
        assert!(!unattributed.ok);
        assert!(unattributed.inconclusive);
    }

    #[test]
    fn compassion_extra_fairness_constraint_is_honored() {
        let obs = vec![ObligationSpec::FairLtl {
            kind: "served",
            label: "Fair & Compassion => G(req -> F(!req))".into(),
            formula: LtlFormula::Always {
                arg: Box::new(LtlFormula::Implies {
                    lhs: Box::new(LtlFormula::Atom { atom: "req" }),
                    rhs: Box::new(LtlFormula::Eventually {
                        arg: Box::new(LtlFormula::Not {
                            arg: Box::new(LtlFormula::Atom { atom: "req" }),
                        }),
                    }),
                }),
            },
            extra_fairness: vec![FairnessConstraint::Compassion {
                enabled: "enabled",
                taken: "done",
            }],
        }];
        let res = check_obligations_graph(
            2,
            0,
            &[(0, 0, 10), (0, 1, 20)],
            false,
            &obs,
            |s, a| match *a {
                "req" => s == 0,
                "enabled" => s == 0,
                "done" => s == 1,
                _ => false,
            },
            |a| (*a).to_string(),
            &ActorMap,
        );
        assert!(res.ok);
    }
}
