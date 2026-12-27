use std::collections::{HashSet, VecDeque};

use crate::analysis::{ActionTransition, ReachabilityGraph};

use super::ast::{CtlFormula, LassoTrace, TemporalCheckResult};
use super::explain::explain_ctl;
use super::graph::KripkeGraph;
use super::vacuity::{AntecedentScope, collect_ctl_antecedents};

// ──────────────────── CTL Model Checker ────────────────────

/// Check a CTL formula against an arbitrary finite transition graph.
///
/// Sink states (0 outgoing edges) receive an implicit stutter self-loop.
pub fn check_ctl_graph<A>(
    num_states: usize,
    initial: usize,
    edges: &[(usize, usize, usize)],
    formula: &CtlFormula<A>,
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
    let sat = eval_ctl(&graph, formula, &eval_atom);
    let satisfied = sat[initial];

    let mut vacuous_antecedents = Vec::new();
    if satisfied {
        let mut antecedents = Vec::new();
        collect_ctl_antecedents(formula, &mut antecedents);
        let mut seen_labels = HashSet::new();
        for (ant, scope) in antecedents {
            let scope_mask = states_at_scope(&graph, initial, scope);
            let ant_sat = eval_ctl(&graph, ant, &eval_atom);
            let ever_holds = (0..num_states).any(|s| scope_mask[s] && ant_sat[s]);
            if !ever_holds {
                let text = explain_ctl(ant, &fmt_atom);
                if seen_labels.insert(text.clone()) {
                    vacuous_antecedents.push(text);
                }
            }
        }
    }

    let trace = if !satisfied {
        Some(extract_ctl_counterexample(
            &graph, initial, formula, &eval_atom,
        ))
    } else {
        extract_ctl_witness(&graph, initial, formula, &eval_atom)
    };

    TemporalCheckResult {
        satisfied,
        vacuous: !vacuous_antecedents.is_empty(),
        vacuous_antecedents,
        trace,
    }
}

fn states_at_scope(graph: &KripkeGraph, initial: usize, scope: AntecedentScope) -> Vec<bool> {
    let n = graph.num_states;
    let depth = match scope {
        AntecedentScope::ExactStep(k) | AntecedentScope::FromStep(k) => k,
    };
    let mut frontier = vec![false; n];
    if initial >= n {
        return frontier;
    }
    frontier[initial] = true;
    for _ in 0..depth {
        let mut next = vec![false; n];
        for (s, &active) in frontier.iter().enumerate() {
            if active {
                for &dst in &graph.succ_unique[s] {
                    next[dst] = true;
                }
            }
        }
        if next == frontier {
            break;
        }
        frontier = next;
    }
    if matches!(scope, AntecedentScope::ExactStep(_)) {
        return frontier;
    }
    let mut reachable = frontier.clone();
    let mut queue: VecDeque<usize> = frontier
        .iter()
        .enumerate()
        .filter_map(|(s, &active)| active.then_some(s))
        .collect();
    while let Some(u) = queue.pop_front() {
        for &v in &graph.succ_unique[u] {
            if !reachable[v] {
                reachable[v] = true;
                queue.push_back(v);
            }
        }
    }
    reachable
}

/// Convenience wrapper checking a CTL formula over a [`ReachabilityGraph`].
///
/// Edge tags in any returned [`LassoTrace`] are `TransitionId::index()`.
pub fn check_ctl<S, Act: ActionTransition, A>(
    graph: &ReachabilityGraph<S, Act>,
    formula: &CtlFormula<A>,
    eval_atom: impl Fn(&S, &A) -> bool,
    fmt_atom: impl Fn(&A) -> String,
) -> TemporalCheckResult {
    let edges: Vec<(usize, usize, usize)> = graph
        .edges
        .iter()
        .map(|(src, dst, a)| (*src, *dst, a.transition_id().index()))
        .collect();
    check_ctl_graph(
        graph.states.len(),
        graph.initial,
        &edges,
        formula,
        |s, a| eval_atom(&graph.states[s], a),
        fmt_atom,
    )
}

fn eval_ctl<A>(
    graph: &KripkeGraph,
    formula: &CtlFormula<A>,
    eval_atom: &impl Fn(usize, &A) -> bool,
) -> Vec<bool> {
    let n = graph.num_states;
    match formula {
        CtlFormula::True => vec![true; n],
        CtlFormula::False => vec![false; n],
        CtlFormula::Atom { atom } => (0..n).map(|s| eval_atom(s, atom)).collect(),
        CtlFormula::Not { arg } => eval_ctl(graph, arg, eval_atom)
            .into_iter()
            .map(|b| !b)
            .collect(),
        CtlFormula::And { args } => {
            let mut acc = vec![true; n];
            for arg in args {
                let sub = eval_ctl(graph, arg, eval_atom);
                for (a, b) in acc.iter_mut().zip(sub) {
                    *a = *a && b;
                }
            }
            acc
        }
        CtlFormula::Or { args } => {
            let mut acc = vec![false; n];
            for arg in args {
                let sub = eval_ctl(graph, arg, eval_atom);
                for (a, b) in acc.iter_mut().zip(sub) {
                    *a = *a || b;
                }
            }
            acc
        }
        CtlFormula::Implies { lhs, rhs } => {
            let l = eval_ctl(graph, lhs, eval_atom);
            let r = eval_ctl(graph, rhs, eval_atom);
            l.into_iter().zip(r).map(|(a, b)| !a || b).collect()
        }
        CtlFormula::Ex { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            (0..n)
                .map(|s| graph.succ_unique[s].iter().any(|&v| p[v]))
                .collect()
        }
        CtlFormula::Ax { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            (0..n)
                .map(|s| graph.succ_unique[s].iter().all(|&v| p[v]))
                .collect()
        }
        CtlFormula::Ef { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            eval_ef(graph, &p)
        }
        CtlFormula::Af { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            eval_af(graph, &p)
        }
        CtlFormula::Eg { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            eval_eg(graph, &p)
        }
        CtlFormula::Ag { arg } => {
            let not_p: Vec<bool> = eval_ctl(graph, arg, eval_atom)
                .into_iter()
                .map(|b| !b)
                .collect();
            eval_ef(graph, &not_p).into_iter().map(|b| !b).collect()
        }
        CtlFormula::Eu { lhs, rhs } => {
            let p = eval_ctl(graph, lhs, eval_atom);
            let q = eval_ctl(graph, rhs, eval_atom);
            eval_eu(graph, &p, &q)
        }
        CtlFormula::Au { lhs, rhs } => {
            let p = eval_ctl(graph, lhs, eval_atom);
            let q = eval_ctl(graph, rhs, eval_atom);
            eval_au(graph, &p, &q)
        }
    }
}

fn eval_ef(graph: &KripkeGraph, target: &[bool]) -> Vec<bool> {
    let mut res = target.to_vec();
    let mut queue = VecDeque::new();
    for (s, &ok) in res.iter().enumerate() {
        if ok {
            queue.push_back(s);
        }
    }
    while let Some(v) = queue.pop_front() {
        for &u in &graph.pred_unique[v] {
            if !res[u] {
                res[u] = true;
                queue.push_back(u);
            }
        }
    }
    res
}

fn eval_af(graph: &KripkeGraph, target: &[bool]) -> Vec<bool> {
    let n = graph.num_states;
    let mut res = target.to_vec();
    let mut remaining: Vec<usize> = (0..n).map(|s| graph.succ_unique[s].len()).collect();
    let mut queue = VecDeque::new();
    for (s, &ok) in res.iter().enumerate() {
        if ok {
            queue.push_back(s);
        }
    }
    while let Some(v) = queue.pop_front() {
        for &u in &graph.pred_unique[v] {
            if !res[u] {
                remaining[u] -= 1;
                if remaining[u] == 0 {
                    res[u] = true;
                    queue.push_back(u);
                }
            }
        }
    }
    res
}

fn eval_eg(graph: &KripkeGraph, hold: &[bool]) -> Vec<bool> {
    let n = graph.num_states;
    let mut z = hold.to_vec();
    let mut out_in_z: Vec<usize> = (0..n)
        .map(|s| graph.succ_unique[s].iter().filter(|&&v| z[v]).count())
        .collect();
    let mut queue = VecDeque::new();
    for s in 0..n {
        if z[s] && out_in_z[s] == 0 {
            z[s] = false;
            queue.push_back(s);
        }
    }
    while let Some(v) = queue.pop_front() {
        for &u in &graph.pred_unique[v] {
            if z[u] {
                out_in_z[u] -= 1;
                if out_in_z[u] == 0 {
                    z[u] = false;
                    queue.push_back(u);
                }
            }
        }
    }
    z
}

fn eval_eu(graph: &KripkeGraph, p: &[bool], q: &[bool]) -> Vec<bool> {
    let mut res = q.to_vec();
    let mut queue = VecDeque::new();
    for (s, &ok) in res.iter().enumerate() {
        if ok {
            queue.push_back(s);
        }
    }
    while let Some(v) = queue.pop_front() {
        for &u in &graph.pred_unique[v] {
            if !res[u] && p[u] {
                res[u] = true;
                queue.push_back(u);
            }
        }
    }
    res
}

fn eval_au(graph: &KripkeGraph, p: &[bool], q: &[bool]) -> Vec<bool> {
    let n = graph.num_states;
    let mut res = q.to_vec();
    let mut remaining: Vec<usize> = (0..n).map(|s| graph.succ_unique[s].len()).collect();
    let mut queue = VecDeque::new();
    for (s, &ok) in res.iter().enumerate() {
        if ok {
            queue.push_back(s);
        }
    }
    while let Some(v) = queue.pop_front() {
        for &u in &graph.pred_unique[v] {
            if !res[u] && p[u] {
                remaining[u] -= 1;
                if remaining[u] == 0 {
                    res[u] = true;
                    queue.push_back(u);
                }
            }
        }
    }
    res
}


fn extract_ctl_counterexample<A>(
    graph: &KripkeGraph,
    start: usize,
    formula: &CtlFormula<A>,
    eval_atom: &impl Fn(usize, &A) -> bool,
) -> LassoTrace {
    match formula {
        CtlFormula::Ag { arg } => {
            let bad: Vec<bool> = eval_ctl(graph, arg, eval_atom)
                .into_iter()
                .map(|b| !b)
                .collect();
            if let Some((prefix_states, prefix_edges)) =
                graph.shortest_path_restricted(start, None, &bad)
            {
                return LassoTrace {
                    prefix_states,
                    prefix_edges,
                    cycle_states: Vec::new(),
                    cycle_edges: Vec::new(),
                };
            }
        }
        CtlFormula::Ax { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            for &(v, tag_opt) in &graph.succ[start] {
                if !p[v] {
                    return match tag_opt {
                        Some(tag) => LassoTrace {
                            prefix_states: vec![start, v],
                            prefix_edges: vec![tag],
                            cycle_states: Vec::new(),
                            cycle_edges: Vec::new(),
                        },
                        None => LassoTrace {
                            prefix_states: vec![start],
                            prefix_edges: Vec::new(),
                            cycle_states: vec![start],
                            cycle_edges: Vec::new(),
                        },
                    };
                }
            }
        }
        CtlFormula::Af { arg } => {
            // !AF p == EG !p
            let not_p: Vec<bool> = eval_ctl(graph, arg, eval_atom)
                .into_iter()
                .map(|b| !b)
                .collect();
            let eg_not_p = eval_eg(graph, &not_p);
            if let Some(lasso) = graph.extract_lasso_in_region(start, &eg_not_p) {
                return lasso;
            }
        }
        CtlFormula::Au { lhs, rhs } => {
            // !A[p U q]: either reach (!p & !q) staying in !q, or cycle in EG !q.
            let p = eval_ctl(graph, lhs, eval_atom);
            let q = eval_ctl(graph, rhs, eval_atom);
            let not_q: Vec<bool> = q.iter().map(|&b| !b).collect();
            let bad: Vec<bool> = p.iter().zip(&q).map(|(&pi, &qi)| !pi && !qi).collect();
            if let Some((prefix_states, prefix_edges)) =
                graph.shortest_path_restricted(start, Some(&not_q), &bad)
            {
                return LassoTrace {
                    prefix_states,
                    prefix_edges,
                    cycle_states: Vec::new(),
                    cycle_edges: Vec::new(),
                };
            }
            let eg_not_q = eval_eg(graph, &not_q);
            if let Some(lasso) = graph.extract_lasso_in_region(start, &eg_not_q) {
                return lasso;
            }
        }
        CtlFormula::And { args } => {
            for arg in args {
                let s = eval_ctl(graph, arg, eval_atom);
                if !s[start] {
                    return extract_ctl_counterexample(graph, start, arg, eval_atom);
                }
            }
        }
        CtlFormula::Implies { rhs, .. } => {
            return extract_ctl_counterexample(graph, start, rhs, eval_atom);
        }
        CtlFormula::Not { arg } => {
            if let Some(w) = extract_ctl_witness(graph, start, arg, eval_atom) {
                return w;
            }
        }
        _ => {}
    }

    LassoTrace {
        prefix_states: vec![start],
        prefix_edges: Vec::new(),
        cycle_states: Vec::new(),
        cycle_edges: Vec::new(),
    }
}

fn extract_ctl_witness<A>(
    graph: &KripkeGraph,
    start: usize,
    formula: &CtlFormula<A>,
    eval_atom: &impl Fn(usize, &A) -> bool,
) -> Option<LassoTrace> {
    match formula {
        CtlFormula::Ef { arg } => {
            let target = eval_ctl(graph, arg, eval_atom);
            let (prefix_states, prefix_edges) =
                graph.shortest_path_restricted(start, None, &target)?;
            Some(LassoTrace {
                prefix_states,
                prefix_edges,
                cycle_states: Vec::new(),
                cycle_edges: Vec::new(),
            })
        }
        CtlFormula::Eu { lhs, rhs } => {
            let p = eval_ctl(graph, lhs, eval_atom);
            let q = eval_ctl(graph, rhs, eval_atom);
            let (prefix_states, prefix_edges) =
                graph.shortest_path_restricted(start, Some(&p), &q)?;
            Some(LassoTrace {
                prefix_states,
                prefix_edges,
                cycle_states: Vec::new(),
                cycle_edges: Vec::new(),
            })
        }
        CtlFormula::Ex { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            for &(v, tag_opt) in &graph.succ[start] {
                if p[v] {
                    return Some(match tag_opt {
                        Some(tag) => LassoTrace {
                            prefix_states: vec![start, v],
                            prefix_edges: vec![tag],
                            cycle_states: Vec::new(),
                            cycle_edges: Vec::new(),
                        },
                        None => LassoTrace {
                            prefix_states: vec![start],
                            prefix_edges: Vec::new(),
                            cycle_states: vec![start],
                            cycle_edges: Vec::new(),
                        },
                    });
                }
            }
            None
        }
        CtlFormula::Eg { arg } => {
            let p = eval_ctl(graph, arg, eval_atom);
            let eg_p = eval_eg(graph, &p);
            graph.extract_lasso_in_region(start, &eg_p)
        }
        _ => None,
    }
}

