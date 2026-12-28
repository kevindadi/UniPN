use std::collections::{HashMap, HashSet};

use crate::analysis::{ActionTransition, ReachabilityGraph};

use super::ast::{FairnessConstraint, LassoTrace, LtlFormula, TemporalCheckResult};
use super::explain::explain_ltl;
use super::gba::find_accepting_lasso_for_nnf;
use super::graph::KripkeGraph;
use super::vacuity::{AntecedentScope, collect_ltl_antecedents};

// ──────────────────── LTL Model Checker (GBA + Streett SCC) ────────────────────

/// Check an LTL formula against an arbitrary finite transition graph under
/// optional fairness constraints.
///
/// Uses Negation Normal Form -> GPVW Generalized Büchi Automaton for `Not(formula)`
/// -> synchronous product with the stutter-extended Kripke graph -> exact
/// Generalized Büchi + Streett (Justice + Compassion) SCC emptiness search.
pub fn check_ltl_graph<A>(
    num_states: usize,
    initial: usize,
    edges: &[(usize, usize, usize)],
    formula: &LtlFormula<A>,
    fairness: &[FairnessConstraint<A>],
    eval_atom: impl Fn(usize, &A) -> bool,
    fmt_atom: impl Fn(&A) -> String,
) -> TemporalCheckResult {
    if num_states == 0 || initial >= num_states {
        return TemporalCheckResult {
            satisfied: false,
            vacuous: false,
            vacuous_antecedents: Vec::new(),
            trace: None,
        };
    }

    let graph = KripkeGraph::new(num_states, edges);

    // Precompute truth tables for all fairness atoms once.
    let fairness_eval = FairnessEval::build(num_states, fairness, &eval_atom);

    // Check `Not(formula)`: a fair accepting cycle in `K x GBA(!formula)` is a
    // counterexample to `formula`.
    let counterexample =
        find_ltl_witness_for_negation(&graph, initial, formula, true, &fairness_eval, &eval_atom);

    if let Some(trace) = counterexample {
        return TemporalCheckResult {
            satisfied: false,
            vacuous: false,
            vacuous_antecedents: Vec::new(),
            trace: Some(trace),
        };
    }

    // Formula holds on all fair paths. Perform non-vacuity check on universal
    // implications: an antecedent `ant` is vacuous iff `Eventually(ant)` is not
    // satisfiable on any fair path (equivalently `Always(Not(ant))` holds on
    // every fair path, i.e., `Not(Always(Not(ant))) == Eventually(ant)` has no
    // fair witness).
    let mut antecedents = Vec::new();
    collect_ltl_antecedents(formula, &mut antecedents);
    let mut vacuous_antecedents = Vec::new();
    let mut seen_labels = HashSet::new();

    for (ant, scope) in antecedents {
        let has_witness =
            find_scoped_antecedent_witness(&graph, initial, ant, scope, &fairness_eval, &eval_atom)
                .is_some();
        if !has_witness {
            let text = explain_ltl(ant, &[], &fmt_atom);
            if seen_labels.insert(text.clone()) {
                vacuous_antecedents.push(text);
            }
        }
    }

    TemporalCheckResult {
        satisfied: true,
        vacuous: !vacuous_antecedents.is_empty(),
        vacuous_antecedents,
        trace: None,
    }
}

/// Convenience wrapper checking an LTL formula over a [`ReachabilityGraph`].
///
/// Edge tags in any returned [`LassoTrace`] are `TransitionId::index()`.
pub fn check_ltl<S, Act: ActionTransition, A>(
    graph: &ReachabilityGraph<S, Act>,
    formula: &LtlFormula<A>,
    fairness: &[FairnessConstraint<A>],
    eval_atom: impl Fn(&S, &A) -> bool,
    fmt_atom: impl Fn(&A) -> String,
) -> TemporalCheckResult {
    let edges: Vec<(usize, usize, usize)> = graph
        .edges
        .iter()
        .map(|(src, dst, a)| (*src, *dst, a.transition_id().index()))
        .collect();
    check_ltl_graph(
        graph.states.len(),
        graph.initial,
        &edges,
        formula,
        fairness,
        |s, a| eval_atom(&graph.states[s], a),
        fmt_atom,
    )
}

fn find_scoped_antecedent_witness<A>(
    graph: &KripkeGraph,
    initial: usize,
    antecedent: &LtlFormula<A>,
    scope: AntecedentScope,
    fairness: &FairnessEval,
    eval_atom: &impl Fn(usize, &A) -> bool,
) -> Option<LassoTrace> {
    let mut interner = AtomInterner::new(graph.num_states);
    let inner = ltl_to_nnf(antecedent, false, &mut interner, eval_atom);
    let mut nnf = match scope {
        AntecedentScope::ExactStep(_) => inner,
        AntecedentScope::FromStep(_) => Nnf::until(Nnf::True, inner),
    };
    let depth = match scope {
        AntecedentScope::ExactStep(k) | AntecedentScope::FromStep(k) => k,
    };
    for _ in 0..depth {
        nnf = Nnf::next(nnf);
    }
    find_accepting_lasso_for_nnf(graph, initial, &nnf, &interner.tables, fairness)
}

fn find_ltl_witness_for_negation<A>(
    graph: &KripkeGraph,
    initial: usize,
    formula: &LtlFormula<A>,
    negated: bool,
    fairness: &FairnessEval,
    eval_atom: &impl Fn(usize, &A) -> bool,
) -> Option<LassoTrace> {
    let mut interner = AtomInterner::new(graph.num_states);
    let nnf = ltl_to_nnf(formula, negated, &mut interner, eval_atom);
    find_accepting_lasso_for_nnf(graph, initial, &nnf, &interner.tables, fairness)
}


// ── Precomputed Fairness Truth Tables ──

pub(super) struct FairnessEval {
    pub(super) justice: Vec<Vec<bool>>,
    pub(super) compassion: Vec<(Vec<bool>, Vec<bool>)>,
}

impl FairnessEval {
    fn build<A>(
        num_states: usize,
        fairness: &[FairnessConstraint<A>],
        eval_atom: &impl Fn(usize, &A) -> bool,
    ) -> Self {
        let mut justice = Vec::new();
        let mut compassion = Vec::new();
        for f in fairness {
            match f {
                FairnessConstraint::Justice { atom } => {
                    justice.push((0..num_states).map(|s| eval_atom(s, atom)).collect());
                }
                FairnessConstraint::Compassion { enabled, taken } => {
                    let en = (0..num_states).map(|s| eval_atom(s, enabled)).collect();
                    let tk = (0..num_states).map(|s| eval_atom(s, taken)).collect();
                    compassion.push((en, tk));
                }
                FairnessConstraint::JusticeExpr { expr } => {
                    justice.push(
                        (0..num_states)
                            .map(|s| expr.eval(&|a| eval_atom(s, a)))
                            .collect(),
                    );
                }
                FairnessConstraint::CompassionExpr { enabled, taken } => {
                    let en = (0..num_states)
                        .map(|s| enabled.eval(&|a| eval_atom(s, a)))
                        .collect();
                    let tk = (0..num_states)
                        .map(|s| taken.eval(&|a| eval_atom(s, a)))
                        .collect();
                    compassion.push((en, tk));
                }
            }
        }
        Self {
            justice,
            compassion,
        }
    }
}

// ── Atom Interning (Zero Bounds on `A`) ──

pub(super) struct AtomInterner {
    num_states: usize,
    tables: Vec<Vec<bool>>,
    by_table: HashMap<Vec<bool>, usize>,
}

impl AtomInterner {
    fn new(num_states: usize) -> Self {
        Self {
            num_states,
            tables: Vec::new(),
            by_table: HashMap::new(),
        }
    }

    fn intern<A>(&mut self, atom: &A, eval_atom: &impl Fn(usize, &A) -> bool) -> usize {
        let table: Vec<bool> = (0..self.num_states).map(|s| eval_atom(s, atom)).collect();
        if let Some(&id) = self.by_table.get(&table) {
            return id;
        }
        let id = self.tables.len();
        self.by_table.insert(table.clone(), id);
        self.tables.push(table);
        id
    }
}

// ── Negation Normal Form ──

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Nnf {
    True,
    False,
    Atom(usize),
    NegAtom(usize),
    And(Box<Nnf>, Box<Nnf>),
    Or(Box<Nnf>, Box<Nnf>),
    Next(Box<Nnf>),
    Until(Box<Nnf>, Box<Nnf>),
    Release(Box<Nnf>, Box<Nnf>),
}

impl Nnf {
    fn and(a: Nnf, b: Nnf) -> Nnf {
        match (&a, &b) {
            (Nnf::False, _) | (_, Nnf::False) => Nnf::False,
            (Nnf::True, _) => b,
            (_, Nnf::True) => a,
            (Nnf::Atom(x), Nnf::NegAtom(y)) | (Nnf::NegAtom(x), Nnf::Atom(y)) if x == y => {
                Nnf::False
            }
            _ if a == b => a,
            _ => Nnf::And(Box::new(a), Box::new(b)),
        }
    }

    fn or(a: Nnf, b: Nnf) -> Nnf {
        match (&a, &b) {
            (Nnf::True, _) | (_, Nnf::True) => Nnf::True,
            (Nnf::False, _) => b,
            (_, Nnf::False) => a,
            (Nnf::Atom(x), Nnf::NegAtom(y)) | (Nnf::NegAtom(x), Nnf::Atom(y)) if x == y => {
                Nnf::True
            }
            _ if a == b => a,
            _ => Nnf::Or(Box::new(a), Box::new(b)),
        }
    }

    fn next(a: Nnf) -> Nnf {
        match a {
            Nnf::True => Nnf::True,
            Nnf::False => Nnf::False,
            other => Nnf::Next(Box::new(other)),
        }
    }

    fn until(a: Nnf, b: Nnf) -> Nnf {
        match (&a, &b) {
            (_, Nnf::True) => Nnf::True,
            (_, Nnf::False) => Nnf::False,
            (Nnf::False, _) => b,
            _ => Nnf::Until(Box::new(a), Box::new(b)),
        }
    }

    fn release(a: Nnf, b: Nnf) -> Nnf {
        match (&a, &b) {
            (_, Nnf::False) => Nnf::False,
            (_, Nnf::True) => Nnf::True,
            (Nnf::True, _) => b,
            _ => Nnf::Release(Box::new(a), Box::new(b)),
        }
    }
}

fn ltl_to_nnf<A>(
    formula: &LtlFormula<A>,
    neg: bool,
    interner: &mut AtomInterner,
    eval_atom: &impl Fn(usize, &A) -> bool,
) -> Nnf {
    match formula {
        LtlFormula::True => {
            if neg {
                Nnf::False
            } else {
                Nnf::True
            }
        }
        LtlFormula::False => {
            if neg {
                Nnf::True
            } else {
                Nnf::False
            }
        }
        LtlFormula::Atom { atom } => {
            let id = interner.intern(atom, eval_atom);
            if neg { Nnf::NegAtom(id) } else { Nnf::Atom(id) }
        }
        LtlFormula::Not { arg } => ltl_to_nnf(arg, !neg, interner, eval_atom),
        LtlFormula::And { args } => {
            if !neg {
                args.iter().fold(Nnf::True, |acc, arg| {
                    Nnf::and(acc, ltl_to_nnf(arg, false, interner, eval_atom))
                })
            } else {
                args.iter().fold(Nnf::False, |acc, arg| {
                    Nnf::or(acc, ltl_to_nnf(arg, true, interner, eval_atom))
                })
            }
        }
        LtlFormula::Or { args } => {
            if !neg {
                args.iter().fold(Nnf::False, |acc, arg| {
                    Nnf::or(acc, ltl_to_nnf(arg, false, interner, eval_atom))
                })
            } else {
                args.iter().fold(Nnf::True, |acc, arg| {
                    Nnf::and(acc, ltl_to_nnf(arg, true, interner, eval_atom))
                })
            }
        }
        LtlFormula::Implies { lhs, rhs } => {
            if !neg {
                Nnf::or(
                    ltl_to_nnf(lhs, true, interner, eval_atom),
                    ltl_to_nnf(rhs, false, interner, eval_atom),
                )
            } else {
                Nnf::and(
                    ltl_to_nnf(lhs, false, interner, eval_atom),
                    ltl_to_nnf(rhs, true, interner, eval_atom),
                )
            }
        }
        LtlFormula::Next { arg } => Nnf::next(ltl_to_nnf(arg, neg, interner, eval_atom)),
        LtlFormula::Eventually { arg } => {
            let sub = ltl_to_nnf(arg, neg, interner, eval_atom);
            if !neg {
                Nnf::until(Nnf::True, sub)
            } else {
                Nnf::release(Nnf::False, sub)
            }
        }
        LtlFormula::Always { arg } => {
            let sub = ltl_to_nnf(arg, neg, interner, eval_atom);
            if !neg {
                Nnf::release(Nnf::False, sub)
            } else {
                Nnf::until(Nnf::True, sub)
            }
        }
        LtlFormula::Until { lhs, rhs } => {
            let l = ltl_to_nnf(lhs, neg, interner, eval_atom);
            let r = ltl_to_nnf(rhs, neg, interner, eval_atom);
            if !neg {
                Nnf::until(l, r)
            } else {
                Nnf::release(l, r)
            }
        }
        LtlFormula::Release { lhs, rhs } => {
            let l = ltl_to_nnf(lhs, neg, interner, eval_atom);
            let r = ltl_to_nnf(rhs, neg, interner, eval_atom);
            if !neg {
                Nnf::release(l, r)
            } else {
                Nnf::until(l, r)
            }
        }
    }
}

