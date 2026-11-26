//! Finite-state CTL and LTL model checking over Kripke graphs and reachability
//! graphs, with fairness constraints, non-vacuity detection, counterexample /
//! witness lasso extraction, and deterministic natural-language explanations.
//!
//! # Stutter-extended semantics
//!
//! Every finite transition graph `(num_states, initial, edges)` is interpreted
//! as a total Kripke structure by adding an implicit stutter self-loop `s -> s`
//! to every **sink state** (a state with zero outgoing edges). Terminating runs
//! therefore become infinite stutter-extended paths, matching standard
//! finite-state CTL and LTL semantics.
//!
//! In [`LassoTrace`], every edge tag stored in `prefix_edges` and `cycle_edges`
//! is guaranteed to be a genuine tag from the caller's `edges` slice. When a
//! lasso cycles solely via a sink state's implicit stutter self-loop,
//! `cycle_states` contains `[sink_state]` and `cycle_edges` is empty.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::analysis::ReachabilityGraph;

// ──────────────────── Formulas & Fairness ────────────────────

/// A Computation Tree Logic (CTL) state formula parameterized by atomic
/// proposition type `A`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CtlFormula<A> {
    True,
    False,
    Atom {
        atom: A,
    },
    Not {
        arg: Box<CtlFormula<A>>,
    },
    And {
        args: Vec<CtlFormula<A>>,
    },
    Or {
        args: Vec<CtlFormula<A>>,
    },
    Implies {
        lhs: Box<CtlFormula<A>>,
        rhs: Box<CtlFormula<A>>,
    },
    Ex {
        arg: Box<CtlFormula<A>>,
    },
    Ax {
        arg: Box<CtlFormula<A>>,
    },
    Ef {
        arg: Box<CtlFormula<A>>,
    },
    Af {
        arg: Box<CtlFormula<A>>,
    },
    Eg {
        arg: Box<CtlFormula<A>>,
    },
    Ag {
        arg: Box<CtlFormula<A>>,
    },
    Eu {
        lhs: Box<CtlFormula<A>>,
        rhs: Box<CtlFormula<A>>,
    },
    Au {
        lhs: Box<CtlFormula<A>>,
        rhs: Box<CtlFormula<A>>,
    },
}

/// A Linear Temporal Logic (LTL) path formula parameterized by atomic
/// proposition type `A`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LtlFormula<A> {
    True,
    False,
    Atom {
        atom: A,
    },
    Not {
        arg: Box<LtlFormula<A>>,
    },
    And {
        args: Vec<LtlFormula<A>>,
    },
    Or {
        args: Vec<LtlFormula<A>>,
    },
    Implies {
        lhs: Box<LtlFormula<A>>,
        rhs: Box<LtlFormula<A>>,
    },
    Next {
        arg: Box<LtlFormula<A>>,
    },
    Eventually {
        arg: Box<LtlFormula<A>>,
    },
    Always {
        arg: Box<LtlFormula<A>>,
    },
    Until {
        lhs: Box<LtlFormula<A>>,
        rhs: Box<LtlFormula<A>>,
    },
    Release {
        lhs: Box<LtlFormula<A>>,
        rhs: Box<LtlFormula<A>>,
    },
}

/// Fairness assumptions restricting infinite paths evaluated by LTL checking.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FairnessConstraint<A> {
    /// Weak fairness (Büchi): `GF atom`.
    Justice { atom: A },
    /// Strong fairness (Streett): `GF enabled -> GF taken`.
    Compassion { enabled: A, taken: A },
}

// ──────────────────── Results & Traces ────────────────────

/// A finite path or infinite lasso path in a transition graph.
///
/// - `prefix_states` has length `k + 1` and `prefix_edges` has length `k`
///   (connecting `prefix_states[i] -> prefix_states[i + 1]`).
/// - For a finite counterexample/witness (e.g. violating `AG p` or witnessing
///   `EF p`), `cycle_states` and `cycle_edges` are empty.
/// - For a real cyclic lasso `c_0 -> c_1 -> ... -> c_{m-1} -> c_0`,
///   `cycle_states` has length `m` and `cycle_edges` has length `m`, with
///   `prefix_states.last() == cycle_states.first()`.
/// - For a sink state stuttering forever via its implicit self-loop,
///   `cycle_states == [sink]` and `cycle_edges` is empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LassoTrace {
    pub prefix_states: Vec<usize>,
    pub prefix_edges: Vec<usize>,
    pub cycle_states: Vec<usize>,
    pub cycle_edges: Vec<usize>,
}

/// Outcome of CTL or LTL model checking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporalCheckResult {
    pub satisfied: bool,
    pub vacuous: bool,
    pub vacuous_antecedents: Vec<String>,
    pub trace: Option<LassoTrace>,
}

// ──────────────────── Internal Kripke Graph ────────────────────

/// Stutter-extended Kripke graph built from `(num_states, edges)`.
struct KripkeGraph {
    num_states: usize,
    /// Outgoing edges `(dst, Some(edge_tag))` for real edges, or `[(s, None)]`
    /// for sink states.
    succ: Vec<Vec<(usize, Option<usize>)>>,
    /// Deduplicated successor state indices (always non-empty for every `s`).
    succ_unique: Vec<Vec<usize>>,
    /// Deduplicated predecessor state indices under `succ_unique`.
    pred_unique: Vec<Vec<usize>>,
}

impl KripkeGraph {
    fn new(num_states: usize, edges: &[(usize, usize, usize)]) -> Self {
        let mut succ: Vec<Vec<(usize, Option<usize>)>> = vec![Vec::new(); num_states];
        for &(src, dst, tag) in edges {
            if src < num_states && dst < num_states {
                succ[src].push((dst, Some(tag)));
            }
        }
        for (s, outs) in succ.iter_mut().enumerate() {
            if outs.is_empty() {
                outs.push((s, None));
            }
        }

        let mut succ_unique: Vec<Vec<usize>> = vec![Vec::new(); num_states];
        let mut pred_unique: Vec<Vec<usize>> = vec![Vec::new(); num_states];
        for s in 0..num_states {
            let mut seen = BTreeSet::new();
            for &(dst, _) in &succ[s] {
                if seen.insert(dst) {
                    succ_unique[s].push(dst);
                    pred_unique[dst].push(s);
                }
            }
        }

        Self {
            num_states,
            succ,
            succ_unique,
            pred_unique,
        }
    }

    fn reachable_from(&self, initial: usize) -> Vec<bool> {
        let mut vis = vec![false; self.num_states];
        if initial >= self.num_states {
            return vis;
        }
        let mut q = VecDeque::from([initial]);
        vis[initial] = true;
        while let Some(u) = q.pop_front() {
            for &v in &self.succ_unique[u] {
                if !vis[v] {
                    vis[v] = true;
                    q.push_back(v);
                }
            }
        }
        vis
    }

    /// Shortest path from `start` to any state with `target[s] == true`,
    /// staying strictly inside states with `allowed[s] == true` (except the
    /// target itself, which must satisfy `target[s]`).
    fn shortest_path_restricted(
        &self,
        start: usize,
        allowed: Option<&[bool]>,
        target: &[bool],
    ) -> Option<(Vec<usize>, Vec<usize>)> {
        if start >= self.num_states {
            return None;
        }
        if target[start] {
            return Some((vec![start], Vec::new()));
        }
        if let Some(allow) = allowed
            && !allow[start]
        {
            return None;
        }

        let mut visited = vec![false; self.num_states];
        let mut parent: Vec<Option<(usize, Option<usize>)>> = vec![None; self.num_states];
        let mut queue = VecDeque::from([start]);
        visited[start] = true;

        while let Some(u) = queue.pop_front() {
            for &(v, tag_opt) in &self.succ[u] {
                if visited[v] {
                    continue;
                }
                if target[v] {
                    parent[v] = Some((u, tag_opt));
                    return Some(reconstruct_prefix(start, v, &parent));
                }
                if allowed.is_none_or(|a| a[v]) {
                    visited[v] = true;
                    parent[v] = Some((u, tag_opt));
                    queue.push_back(v);
                }
            }
        }
        None
    }

    /// Extract a lasso starting at `start` staying entirely within `region`
    /// (where `region` is guaranteed to satisfy `EG region` at `start`).
    fn extract_lasso_in_region(&self, start: usize, region: &[bool]) -> Option<LassoTrace> {
        if start >= self.num_states || !region[start] {
            return None;
        }

        // Compute non-trivial SCCs inside `region` reachable from `start`.
        let mut reachable = vec![false; self.num_states];
        let mut parent: Vec<Option<(usize, Option<usize>)>> = vec![None; self.num_states];
        let mut q = VecDeque::from([start]);
        reachable[start] = true;
        let mut bfs_order = Vec::new();
        while let Some(u) = q.pop_front() {
            bfs_order.push(u);
            for &(v, tag_opt) in &self.succ[u] {
                if region[v] && !reachable[v] {
                    reachable[v] = true;
                    parent[v] = Some((u, tag_opt));
                    q.push_back(v);
                }
            }
        }

        let sccs = tarjan_sccs(self.num_states, &self.succ_unique, &reachable);
        let mut in_nontrivial_scc = vec![false; self.num_states];
        let mut scc_id = vec![usize::MAX; self.num_states];
        for (cid, comp) in sccs.iter().enumerate() {
            let nontrivial =
                comp.len() > 1 || (comp.len() == 1 && self.succ_unique[comp[0]].contains(&comp[0]));
            if nontrivial {
                for &u in comp {
                    in_nontrivial_scc[u] = true;
                    scc_id[u] = cid;
                }
            }
        }

        // Pick the closest state in BFS order that belongs to a non-trivial SCC.
        let entry = bfs_order.into_iter().find(|&u| in_nontrivial_scc[u])?;
        let cid = scc_id[entry];

        let (prefix_states, prefix_edges) = reconstruct_prefix(start, entry, &parent);

        // Find shortest non-empty cycle from `entry` back to `entry` inside SCC `cid`.
        let (cycle_states, cycle_edges) =
            self.shortest_cycle_in_set(entry, |u| scc_id[u] == cid)?;

        Some(LassoTrace {
            prefix_states,
            prefix_edges,
            cycle_states,
            cycle_edges,
        })
    }

    /// Shortest non-empty cycle `entry -> ... -> entry` staying inside `in_set`.
    fn shortest_cycle_in_set(
        &self,
        entry: usize,
        in_set: impl Fn(usize) -> bool,
    ) -> Option<(Vec<usize>, Vec<usize>)> {
        // Direct self-loop check first.
        for &(v, tag_opt) in &self.succ[entry] {
            if v == entry {
                return match tag_opt {
                    Some(tag) => Some((vec![entry], vec![tag])),
                    None => Some((vec![entry], Vec::new())),
                };
            }
        }

        let mut visited = vec![false; self.num_states];
        let mut parent: Vec<Option<(usize, Option<usize>)>> = vec![None; self.num_states];
        let mut queue = VecDeque::new();

        for &(v, tag_opt) in &self.succ[entry] {
            if in_set(v) && !visited[v] {
                visited[v] = true;
                parent[v] = Some((entry, tag_opt));
                queue.push_back(v);
            }
        }

        while let Some(u) = queue.pop_front() {
            for &(v, tag_opt) in &self.succ[u] {
                if v == entry {
                    // Reconstruct entry -> ... -> u -> entry.
                    let mut states = vec![u];
                    let mut edges = Vec::new();
                    if let Some(tag) = tag_opt {
                        edges.push(tag);
                    }
                    let mut cur = u;
                    while cur != entry {
                        let (p, p_tag) = parent[cur]?;
                        states.push(p);
                        if let Some(tag) = p_tag {
                            edges.push(tag);
                        }
                        cur = p;
                    }
                    states.reverse();
                    edges.reverse();
                    return Some((states, edges));
                }
                if in_set(v) && !visited[v] {
                    visited[v] = true;
                    parent[v] = Some((u, tag_opt));
                    queue.push_back(v);
                }
            }
        }
        None
    }
}

fn reconstruct_prefix(
    start: usize,
    target: usize,
    parent: &[Option<(usize, Option<usize>)>],
) -> (Vec<usize>, Vec<usize>) {
    let mut states = vec![target];
    let mut edges = Vec::new();
    let mut cur = target;
    while cur != start {
        if let Some((p, tag_opt)) = parent[cur] {
            states.push(p);
            if let Some(tag) = tag_opt {
                edges.push(tag);
            }
            cur = p;
        } else {
            break;
        }
    }
    states.reverse();
    edges.reverse();
    (states, edges)
}

// ──────────────────── Iterative Tarjan SCC ────────────────────

/// Iterative Tarjan strongly connected components over nodes where `active[u]`
/// is true.
fn tarjan_sccs(num_nodes: usize, adj: &[Vec<usize>], active: &[bool]) -> Vec<Vec<usize>> {
    let mut index_counter: usize = 0;
    let mut indices: Vec<Option<usize>> = vec![None; num_nodes];
    let mut lowlink: Vec<usize> = vec![0; num_nodes];
    let mut on_stack: Vec<bool> = vec![false; num_nodes];
    let mut tarjan_stack: Vec<usize> = Vec::new();
    let mut call_stack: Vec<(usize, usize)> = Vec::new();
    let mut sccs: Vec<Vec<usize>> = Vec::new();

    for start in 0..num_nodes {
        if !active[start] || indices[start].is_some() {
            continue;
        }
        indices[start] = Some(index_counter);
        lowlink[start] = index_counter;
        index_counter += 1;
        tarjan_stack.push(start);
        on_stack[start] = true;
        call_stack.push((start, 0));

        while let Some(&mut (v, ref mut ei)) = call_stack.last_mut() {
            if *ei < adj[v].len() {
                let w = adj[v][*ei];
                *ei += 1;
                if !active[w] {
                    continue;
                }
                if indices[w].is_none() {
                    indices[w] = Some(index_counter);
                    lowlink[w] = index_counter;
                    index_counter += 1;
                    tarjan_stack.push(w);
                    on_stack[w] = true;
                    call_stack.push((w, 0));
                } else if on_stack[w] {
                    lowlink[v] = lowlink[v].min(indices[w].unwrap());
                }
            } else {
                call_stack.pop();
                if let Some(&(parent, _)) = call_stack.last() {
                    lowlink[parent] = lowlink[parent].min(lowlink[v]);
                }
                if lowlink[v] == indices[v].unwrap() {
                    let mut comp = Vec::new();
                    while let Some(u) = tarjan_stack.pop() {
                        on_stack[u] = false;
                        comp.push(u);
                        if u == v {
                            break;
                        }
                    }
                    sccs.push(comp);
                }
            }
        }
    }

    sccs
}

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
        let reachable = graph.reachable_from(initial);
        let mut antecedents = Vec::new();
        collect_ctl_antecedents(formula, &mut antecedents);
        let mut seen_labels = HashSet::new();
        for ant in antecedents {
            let ant_sat = eval_ctl(&graph, ant, &eval_atom);
            let ever_holds = (0..num_states).any(|s| reachable[s] && ant_sat[s]);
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

/// Convenience wrapper checking a CTL formula over a [`ReachabilityGraph`].
///
/// Edge tags in any returned [`LassoTrace`] are `TransitionId::index()`.
pub fn check_ctl<S, A>(
    graph: &ReachabilityGraph<S>,
    formula: &CtlFormula<A>,
    eval_atom: impl Fn(&S, &A) -> bool,
    fmt_atom: impl Fn(&A) -> String,
) -> TemporalCheckResult {
    let edges: Vec<(usize, usize, usize)> = graph
        .edges
        .iter()
        .map(|&(src, dst, t)| (src, dst, t.index()))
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

fn collect_ctl_antecedents<'a, A>(formula: &'a CtlFormula<A>, out: &mut Vec<&'a CtlFormula<A>>) {
    match formula {
        CtlFormula::Implies { lhs, rhs } => {
            out.push(lhs);
            collect_ctl_antecedents(rhs, out);
        }
        CtlFormula::And { args } => {
            for arg in args {
                collect_ctl_antecedents(arg, out);
            }
        }
        CtlFormula::Ag { arg } | CtlFormula::Af { arg } | CtlFormula::Ax { arg } => {
            collect_ctl_antecedents(arg, out);
        }
        CtlFormula::Au { rhs, .. } => {
            collect_ctl_antecedents(rhs, out);
        }
        _ => {}
    }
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

    for ant in antecedents {
        let has_witness =
            find_eventually_witness(&graph, initial, ant, &fairness_eval, &eval_atom).is_some();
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
pub fn check_ltl<S, A>(
    graph: &ReachabilityGraph<S>,
    formula: &LtlFormula<A>,
    fairness: &[FairnessConstraint<A>],
    eval_atom: impl Fn(&S, &A) -> bool,
    fmt_atom: impl Fn(&A) -> String,
) -> TemporalCheckResult {
    let edges: Vec<(usize, usize, usize)> = graph
        .edges
        .iter()
        .map(|&(src, dst, t)| (src, dst, t.index()))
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

fn find_eventually_witness<A>(
    graph: &KripkeGraph,
    initial: usize,
    antecedent: &LtlFormula<A>,
    fairness: &FairnessEval,
    eval_atom: &impl Fn(usize, &A) -> bool,
) -> Option<LassoTrace> {
    let mut interner = AtomInterner::new(graph.num_states);
    let inner = ltl_to_nnf(antecedent, false, &mut interner, eval_atom);
    let nnf = Nnf::until(Nnf::True, inner);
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

fn collect_ltl_antecedents<'a, A>(formula: &'a LtlFormula<A>, out: &mut Vec<&'a LtlFormula<A>>) {
    match formula {
        LtlFormula::Implies { lhs, rhs } => {
            out.push(lhs);
            collect_ltl_antecedents(rhs, out);
        }
        LtlFormula::And { args } => {
            for arg in args {
                collect_ltl_antecedents(arg, out);
            }
        }
        LtlFormula::Always { arg } | LtlFormula::Next { arg } => {
            collect_ltl_antecedents(arg, out);
        }
        _ => {}
    }
}

// ── Precomputed Fairness Truth Tables ──

struct FairnessEval {
    justice: Vec<Vec<bool>>,
    compassion: Vec<(Vec<bool>, Vec<bool>)>,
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
            }
        }
        Self {
            justice,
            compassion,
        }
    }
}

// ── Atom Interning (Zero Bounds on `A`) ──

struct AtomInterner {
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
enum Nnf {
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

// ── GPVW Generalized Büchi Automaton ──

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubfNode {
    True,
    False,
    Atom(usize),
    NegAtom(usize),
    And(usize, usize),
    Or(usize, usize),
    Next(usize),
    Until(usize, usize),
    Release(usize, usize),
}

struct SubfTable {
    nodes: Vec<SubfNode>,
    by_nnf: HashMap<Nnf, usize>,
    /// Pairs `(until_id, rhs_id)` for every `Until` subformula.
    untils: Vec<(usize, usize)>,
}

impl SubfTable {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            by_nnf: HashMap::new(),
            untils: Vec::new(),
        }
    }

    fn intern(&mut self, nnf: &Nnf) -> usize {
        if let Some(&id) = self.by_nnf.get(nnf) {
            return id;
        }
        let node = match nnf {
            Nnf::True => SubfNode::True,
            Nnf::False => SubfNode::False,
            Nnf::Atom(a) => SubfNode::Atom(*a),
            Nnf::NegAtom(a) => SubfNode::NegAtom(*a),
            Nnf::And(l, r) => SubfNode::And(self.intern(l), self.intern(r)),
            Nnf::Or(l, r) => SubfNode::Or(self.intern(l), self.intern(r)),
            Nnf::Next(x) => SubfNode::Next(self.intern(x)),
            Nnf::Until(l, r) => SubfNode::Until(self.intern(l), self.intern(r)),
            Nnf::Release(l, r) => SubfNode::Release(self.intern(l), self.intern(r)),
        };
        let id = self.nodes.len();
        self.nodes.push(node);
        self.by_nnf.insert(nnf.clone(), id);
        if let SubfNode::Until(_, rhs) = node {
            self.untils.push((id, rhs));
        }
        id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Incoming {
    Init,
    Node(usize),
}

struct Gba {
    initial_states: Vec<usize>,
    /// Outgoing GBA transitions per state.
    transitions: Vec<Vec<usize>>,
    /// Required positive atom IDs at each GBA state.
    pos_atoms: Vec<Vec<usize>>,
    /// Required negative atom IDs at each GBA state.
    neg_atoms: Vec<Vec<usize>>,
    /// `accepting[q][k]` is true iff GBA state `q` belongs to the `k`-th
    /// generalized Büchi acceptance set (one per `Until` subformula).
    accepting: Vec<Vec<bool>>,
    num_acceptance_sets: usize,
}

impl Gba {
    fn from_nnf(nnf: &Nnf) -> Self {
        let mut table = SubfTable::new();
        let root_id = table.intern(nnf);

        struct ExpandTask {
            incoming: Incoming,
            new: BTreeSet<usize>,
            now: BTreeSet<usize>,
            next: BTreeSet<usize>,
        }

        struct RawNode {
            incoming: BTreeSet<Incoming>,
            now: Vec<usize>,
        }

        let mut raw_nodes: Vec<RawNode> = Vec::new();
        let mut by_key: BTreeMap<(Vec<usize>, Vec<usize>), usize> = BTreeMap::new();
        let mut worklist: Vec<ExpandTask> = vec![ExpandTask {
            incoming: Incoming::Init,
            new: BTreeSet::from([root_id]),
            now: BTreeSet::new(),
            next: BTreeSet::new(),
        }];

        while let Some(mut task) = worklist.pop() {
            let Some(f) = task.new.pop_first() else {
                // Finished expanding `new`; finalize or merge node.
                let now_vec: Vec<usize> = task.now.into_iter().collect();
                let next_vec: Vec<usize> = task.next.iter().copied().collect();
                let key = (now_vec.clone(), next_vec);
                if let Some(&existing) = by_key.get(&key) {
                    raw_nodes[existing].incoming.insert(task.incoming);
                } else {
                    let q_id = raw_nodes.len();
                    raw_nodes.push(RawNode {
                        incoming: BTreeSet::from([task.incoming]),
                        now: now_vec,
                    });
                    by_key.insert(key, q_id);
                    worklist.push(ExpandTask {
                        incoming: Incoming::Node(q_id),
                        new: task.next,
                        now: BTreeSet::new(),
                        next: BTreeSet::new(),
                    });
                }
                continue;
            };

            if task.now.contains(&f) {
                worklist.push(task);
                continue;
            }

            match table.nodes[f] {
                SubfNode::False => {
                    // Contradiction; drop branch.
                }
                SubfNode::True => {
                    task.now.insert(f);
                    worklist.push(task);
                }
                SubfNode::Atom(a) => {
                    let contradicts = task
                        .now
                        .iter()
                        .any(|&g| matches!(table.nodes[g], SubfNode::NegAtom(b) if b == a));
                    if !contradicts {
                        task.now.insert(f);
                        worklist.push(task);
                    }
                }
                SubfNode::NegAtom(a) => {
                    let contradicts = task
                        .now
                        .iter()
                        .any(|&g| matches!(table.nodes[g], SubfNode::Atom(b) if b == a));
                    if !contradicts {
                        task.now.insert(f);
                        worklist.push(task);
                    }
                }
                SubfNode::And(l, r) => {
                    task.now.insert(f);
                    if !task.now.contains(&l) {
                        task.new.insert(l);
                    }
                    if !task.now.contains(&r) {
                        task.new.insert(r);
                    }
                    worklist.push(task);
                }
                SubfNode::Next(x) => {
                    task.now.insert(f);
                    task.next.insert(x);
                    worklist.push(task);
                }
                SubfNode::Or(l, r) => {
                    task.now.insert(f);
                    let mut branch2 = ExpandTask {
                        incoming: task.incoming,
                        new: task.new.clone(),
                        now: task.now.clone(),
                        next: task.next.clone(),
                    };
                    if !task.now.contains(&l) {
                        task.new.insert(l);
                    }
                    if !branch2.now.contains(&r) {
                        branch2.new.insert(r);
                    }
                    worklist.push(branch2);
                    worklist.push(task);
                }
                SubfNode::Until(l, r) => {
                    task.now.insert(f);
                    // Branch 2 (defer): require `l` now and `f` next.
                    let mut defer = ExpandTask {
                        incoming: task.incoming,
                        new: task.new.clone(),
                        now: task.now.clone(),
                        next: task.next.clone(),
                    };
                    if !defer.now.contains(&l) {
                        defer.new.insert(l);
                    }
                    defer.next.insert(f);
                    // Branch 1 (fulfill now): require `r` now.
                    if !task.now.contains(&r) {
                        task.new.insert(r);
                    }
                    worklist.push(defer);
                    worklist.push(task);
                }
                SubfNode::Release(l, r) => {
                    task.now.insert(f);
                    // Branch 2 (keep releasing): require `r` now and `f` next.
                    let mut keep = ExpandTask {
                        incoming: task.incoming,
                        new: task.new.clone(),
                        now: task.now.clone(),
                        next: task.next.clone(),
                    };
                    if !keep.now.contains(&r) {
                        keep.new.insert(r);
                    }
                    keep.next.insert(f);
                    // Branch 1 (release now): require both `l` and `r` now.
                    if !task.now.contains(&l) {
                        task.new.insert(l);
                    }
                    if !task.now.contains(&r) {
                        task.new.insert(r);
                    }
                    worklist.push(keep);
                    worklist.push(task);
                }
            }
        }

        let num_q = raw_nodes.len();
        let mut initial_states = Vec::new();
        let mut transitions = vec![Vec::new(); num_q];
        let mut pos_atoms = vec![Vec::new(); num_q];
        let mut neg_atoms = vec![Vec::new(); num_q];
        let mut accepting = vec![vec![false; table.untils.len()]; num_q];

        for (q, raw) in raw_nodes.iter().enumerate() {
            for &inc in &raw.incoming {
                match inc {
                    Incoming::Init => initial_states.push(q),
                    Incoming::Node(prev) => transitions[prev].push(q),
                }
            }
            for &sub_id in &raw.now {
                match table.nodes[sub_id] {
                    SubfNode::Atom(a) => pos_atoms[q].push(a),
                    SubfNode::NegAtom(a) => neg_atoms[q].push(a),
                    _ => {}
                }
            }
            for (k, &(until_id, rhs_id)) in table.untils.iter().enumerate() {
                let has_until = raw.now.binary_search(&until_id).is_ok();
                let has_rhs = raw.now.binary_search(&rhs_id).is_ok();
                accepting[q][k] = !has_until || has_rhs;
            }
        }

        Self {
            initial_states,
            transitions,
            pos_atoms,
            neg_atoms,
            accepting,
            num_acceptance_sets: table.untils.len(),
        }
    }

    fn matches_state(&self, q: usize, s: usize, atom_tables: &[Vec<bool>]) -> bool {
        self.pos_atoms[q].iter().all(|&a| atom_tables[a][s])
            && self.neg_atoms[q].iter().all(|&a| !atom_tables[a][s])
    }
}

// ── Synchronous Product + Fair Accepting Cycle Search ──

fn find_accepting_lasso_for_nnf(
    graph: &KripkeGraph,
    initial: usize,
    nnf: &Nnf,
    atom_tables: &[Vec<bool>],
    fairness: &FairnessEval,
) -> Option<LassoTrace> {
    let gba = Gba::from_nnf(nnf);
    if gba.initial_states.is_empty() {
        return None;
    }

    // Build reachable synchronous product graph `(kripke_state, gba_state)`.
    let mut prod_states: Vec<(usize, usize)> = Vec::new();
    let mut state_to_id: HashMap<(usize, usize), usize> = HashMap::new();
    let mut prod_edges: Vec<Vec<(usize, Option<usize>)>> = Vec::new();
    let mut prod_adj_unique: Vec<Vec<usize>> = Vec::new();
    let mut initial_prod: Vec<usize> = Vec::new();
    let mut bfs_parent: Vec<Option<(usize, Option<usize>)>> = Vec::new();
    let mut queue: VecDeque<usize> = VecDeque::new();

    for &q0 in &gba.initial_states {
        if gba.matches_state(q0, initial, atom_tables) {
            let pair = (initial, q0);
            if let std::collections::hash_map::Entry::Vacant(e) = state_to_id.entry(pair) {
                let id = prod_states.len();
                e.insert(id);
                prod_states.push(pair);
                prod_edges.push(Vec::new());
                prod_adj_unique.push(Vec::new());
                bfs_parent.push(None);
                initial_prod.push(id);
                queue.push_back(id);
            }
        }
    }

    while let Some(pid) = queue.pop_front() {
        let (s, q) = prod_states[pid];
        let mut seen_dst = BTreeSet::new();
        for &(s_next, edge_tag) in &graph.succ[s] {
            for &q_next in &gba.transitions[q] {
                if !gba.matches_state(q_next, s_next, atom_tables) {
                    continue;
                }
                let next_pair = (s_next, q_next);
                let next_id = if let Some(&id) = state_to_id.get(&next_pair) {
                    id
                } else {
                    let id = prod_states.len();
                    state_to_id.insert(next_pair, id);
                    prod_states.push(next_pair);
                    prod_edges.push(Vec::new());
                    prod_adj_unique.push(Vec::new());
                    bfs_parent.push(Some((pid, edge_tag)));
                    queue.push_back(id);
                    id
                };
                prod_edges[pid].push((next_id, edge_tag));
                if seen_dst.insert(next_id) {
                    prod_adj_unique[pid].push(next_id);
                }
            }
        }
    }

    if prod_states.is_empty() {
        return None;
    }

    // Exact Generalized Büchi + Streett (Justice + Compassion) SCC emptiness.
    let all_active = vec![true; prod_states.len()];
    let accepting_scc =
        find_fair_accepting_scc(&prod_states, &prod_adj_unique, &all_active, &gba, fairness)?;

    // Build concrete lasso: shortest prefix to `accepting_scc` + witness cycle
    // visiting all GBA, Justice, and triggered Compassion obligations.
    Some(reconstruct_fair_lasso(
        &prod_states,
        &prod_edges,
        &bfs_parent,
        &accepting_scc,
        &gba,
        fairness,
    ))
}

fn find_fair_accepting_scc(
    prod_states: &[(usize, usize)],
    adj: &[Vec<usize>],
    active: &[bool],
    gba: &Gba,
    fairness: &FairnessEval,
) -> Option<Vec<usize>> {
    let sccs = tarjan_sccs(prod_states.len(), adj, active);

    for comp in sccs {
        let nontrivial = comp.len() > 1 || (comp.len() == 1 && adj[comp[0]].contains(&comp[0]));
        if !nontrivial {
            continue;
        }

        // Check all GBA generalized Büchi acceptance sets.
        let mut gba_ok = true;
        for k in 0..gba.num_acceptance_sets {
            if !comp.iter().any(|&p| gba.accepting[prod_states[p].1][k]) {
                gba_ok = false;
                break;
            }
        }
        if !gba_ok {
            continue;
        }

        // Check all Justice (`GF atom`) fairness constraints.
        let mut justice_ok = true;
        for j_table in &fairness.justice {
            if !comp.iter().any(|&p| j_table[prod_states[p].0]) {
                justice_ok = false;
                break;
            }
        }
        if !justice_ok {
            continue;
        }

        // Check all Compassion (`GF enabled -> GF taken`) constraints.
        let mut violated_compassion = Vec::new();
        for (ci, (en_table, tk_table)) in fairness.compassion.iter().enumerate() {
            let has_enabled = comp.iter().any(|&p| en_table[prod_states[p].0]);
            if has_enabled && !comp.iter().any(|&p| tk_table[prod_states[p].0]) {
                violated_compassion.push(ci);
            }
        }

        if violated_compassion.is_empty() {
            return Some(comp);
        }

        // Streett decomposition: any fair sub-cycle inside `comp` must avoid
        // every state where a violated compassion's `enabled` holds.
        let mut sub_active = vec![false; prod_states.len()];
        let mut remaining = 0usize;
        for &p in &comp {
            let s = prod_states[p].0;
            let forbidden = violated_compassion
                .iter()
                .any(|&ci| fairness.compassion[ci].0[s]);
            if !forbidden {
                sub_active[p] = true;
                remaining += 1;
            }
        }
        if remaining > 0
            && let Some(found) =
                find_fair_accepting_scc(prod_states, adj, &sub_active, gba, fairness)
        {
            return Some(found);
        }
    }

    None
}

fn reconstruct_fair_lasso(
    prod_states: &[(usize, usize)],
    prod_edges: &[Vec<(usize, Option<usize>)>],
    bfs_parent: &[Option<(usize, Option<usize>)>],
    scc: &[usize],
    gba: &Gba,
    fairness: &FairnessEval,
) -> LassoTrace {
    let mut in_scc = vec![false; prod_states.len()];
    for &p in scc {
        in_scc[p] = true;
    }

    // Pick the earliest-discovered BFS node in `scc` as the lasso entry point
    // (minimizes prefix length).
    let entry = *scc.iter().min().expect("accepting SCC is non-empty");

    // Reconstruct prefix from initial product state to `entry`, collapsing any
    // implicit sink-stutter steps (`tag_opt == None`) so the invariant
    // `prefix_states.len() == prefix_edges.len() + 1` always holds.
    let mut rev_steps: Vec<(usize, Option<usize>)> = Vec::new();
    let mut cur = entry;
    while let Some((p, tag_opt)) = bfs_parent[cur] {
        rev_steps.push((cur, tag_opt));
        cur = p;
    }
    rev_steps.reverse();
    let mut prefix_states = vec![prod_states[cur].0];
    let mut prefix_edges = Vec::new();
    for (next_p, tag_opt) in rev_steps {
        if let Some(tag) = tag_opt {
            prefix_edges.push(tag);
            prefix_states.push(prod_states[next_p].0);
        }
    }

    // Collect all liveness obligations the cycle must hit inside `scc`:
    //   1. Each GBA acceptance set `0..num_acceptance_sets`
    //   2. Each Justice constraint
    //   3. Each Compassion constraint whose `enabled` appears in `scc` (must hit `taken`)
    let mut obligations: Vec<Vec<bool>> = Vec::new();
    for k in 0..gba.num_acceptance_sets {
        let mut mask = vec![false; prod_states.len()];
        for &p in scc {
            if gba.accepting[prod_states[p].1][k] {
                mask[p] = true;
            }
        }
        obligations.push(mask);
    }
    for j_table in &fairness.justice {
        let mut mask = vec![false; prod_states.len()];
        for &p in scc {
            if j_table[prod_states[p].0] {
                mask[p] = true;
            }
        }
        obligations.push(mask);
    }
    for (en_table, tk_table) in &fairness.compassion {
        if scc.iter().any(|&p| en_table[prod_states[p].0]) {
            let mut mask = vec![false; prod_states.len()];
            for &p in scc {
                if tk_table[prod_states[p].0] {
                    mask[p] = true;
                }
            }
            obligations.push(mask);
        }
    }

    // Stitch shortest segments inside `scc` from `entry` hitting all obligations
    // and returning to `entry`.
    let mut satisfied_obs = vec![false; obligations.len()];
    for (oi, mask) in obligations.iter().enumerate() {
        if mask[entry] {
            satisfied_obs[oi] = true;
        }
    }

    let mut cycle_prod_steps: Vec<(usize, Option<usize>)> = Vec::new();
    let mut cur = entry;

    while let Some(next_oi) = satisfied_obs.iter().position(|&done| !done) {
        let seg =
            shortest_segment_in_scc(cur, &in_scc, prod_edges, |p| obligations[next_oi][p], false)
                .expect("obligation must be reachable inside SCC");
        for &(src, tag_opt, dst) in &seg {
            cycle_prod_steps.push((src, tag_opt));
            for (oi, mask) in obligations.iter().enumerate() {
                if mask[dst] {
                    satisfied_obs[oi] = true;
                }
            }
            cur = dst;
        }
    }

    // Close the cycle back to `entry`, taking at least 1 step if empty so far.
    let must_move = cycle_prod_steps.is_empty();
    if cur != entry || must_move {
        let back = shortest_segment_in_scc(cur, &in_scc, prod_edges, |p| p == entry, must_move)
            .expect("entry must be reachable from every node in its SCC");
        for &(src, tag_opt, _) in &back {
            cycle_prod_steps.push((src, tag_opt));
        }
    }

    // Project product cycle to Kripke states & real edge tags.
    // A sink Kripke state's SCC consists solely of implicit stutter self-loops
    // (`tag_opt == None`); every other SCC uses strictly real edges (`Some(tag)`).
    let all_stutter = cycle_prod_steps.iter().all(|(_, tag)| tag.is_none());
    let (cycle_states, cycle_edges) = if all_stutter {
        (vec![prod_states[entry].0], Vec::new())
    } else {
        let mut cs = Vec::with_capacity(cycle_prod_steps.len());
        let mut ce = Vec::with_capacity(cycle_prod_steps.len());
        for (p, tag_opt) in cycle_prod_steps {
            cs.push(prod_states[p].0);
            if let Some(tag) = tag_opt {
                ce.push(tag);
            }
        }
        (cs, ce)
    };

    LassoTrace {
        prefix_states,
        prefix_edges,
        cycle_states,
        cycle_edges,
    }
}

/// Shortest path inside `in_scc` from `start` to any node satisfying `goal`.
/// Returns a sequence of `(src, edge_tag, dst)` steps.
fn shortest_segment_in_scc(
    start: usize,
    in_scc: &[bool],
    edges: &[Vec<(usize, Option<usize>)>],
    goal: impl Fn(usize) -> bool,
    require_non_empty: bool,
) -> Option<Vec<(usize, Option<usize>, usize)>> {
    if !require_non_empty && goal(start) {
        return Some(Vec::new());
    }

    let n = in_scc.len();
    let mut visited = vec![false; n];
    let mut parent: Vec<Option<(usize, Option<usize>)>> = vec![None; n];
    let mut queue = VecDeque::new();

    if !require_non_empty {
        visited[start] = true;
    }

    for &(v, tag_opt) in &edges[start] {
        if !in_scc[v] {
            continue;
        }
        if goal(v) {
            return Some(vec![(start, tag_opt, v)]);
        }
        if !visited[v] {
            visited[v] = true;
            parent[v] = Some((start, tag_opt));
            queue.push_back(v);
        }
    }

    while let Some(u) = queue.pop_front() {
        for &(v, tag_opt) in &edges[u] {
            if !in_scc[v] {
                continue;
            }
            if goal(v) {
                let mut steps = vec![(u, tag_opt, v)];
                let mut cur = u;
                while cur != start {
                    let (p, p_tag) = parent[cur]?;
                    steps.push((p, p_tag, cur));
                    cur = p;
                }
                steps.reverse();
                return Some(steps);
            }
            if !visited[v] {
                visited[v] = true;
                parent[v] = Some((u, tag_opt));
                queue.push_back(v);
            }
        }
    }

    None
}

// ──────────────────── Human-Readable Renderers ────────────────────

/// Render a CTL formula as a deterministic, human-readable explanation.
pub fn explain_ctl<A>(formula: &CtlFormula<A>, fmt_atom: impl Fn(&A) -> String) -> String {
    explain_ctl_inner(formula, &fmt_atom, false)
}

fn explain_ctl_inner<A>(
    formula: &CtlFormula<A>,
    fmt_atom: &impl Fn(&A) -> String,
    parenthesize: bool,
) -> String {
    let wrap = |s: String| {
        if parenthesize { format!("({s})") } else { s }
    };
    match formula {
        CtlFormula::True => "true".to_owned(),
        CtlFormula::False => "false".to_owned(),
        CtlFormula::Atom { atom } => fmt_atom(atom),
        CtlFormula::Not { arg } => {
            let inner = explain_ctl_inner(
                arg,
                fmt_atom,
                !matches!(
                    **arg,
                    CtlFormula::Atom { .. } | CtlFormula::True | CtlFormula::False
                ),
            );
            format!("not {inner}")
        }
        CtlFormula::And { args } => match args.as_slice() {
            [] => "true".to_owned(),
            [only] => explain_ctl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ctl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" and "))
            }
        },
        CtlFormula::Or { args } => match args.as_slice() {
            [] => "false".to_owned(),
            [only] => explain_ctl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ctl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" or "))
            }
        },
        CtlFormula::Implies { lhs, rhs } => {
            let l = explain_ctl_inner(lhs, fmt_atom, true);
            let r = explain_ctl_inner(rhs, fmt_atom, true);
            wrap(format!("if {l} then {r}"))
        }
        CtlFormula::Ex { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("there exists a next step where {inner}"))
        }
        CtlFormula::Ax { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("at every next step, {inner}"))
        }
        CtlFormula::Ef { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("there exists a path reaching {inner}"))
        }
        CtlFormula::Af { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("eventually on every path, {inner}"))
        }
        CtlFormula::Eg { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("there exists a path where always {inner}"))
        }
        CtlFormula::Ag { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("always on every path, {inner}"))
        }
        CtlFormula::Eu { lhs, rhs } => {
            let l = explain_ctl_inner(lhs, fmt_atom, true);
            let r = explain_ctl_inner(rhs, fmt_atom, true);
            wrap(format!("there exists a path where {l} holds until {r}"))
        }
        CtlFormula::Au { lhs, rhs } => {
            let l = explain_ctl_inner(lhs, fmt_atom, true);
            let r = explain_ctl_inner(rhs, fmt_atom, true);
            wrap(format!("on every path, {l} holds until {r}"))
        }
    }
}

/// Render an LTL formula and its fairness constraints as a deterministic,
/// human-readable explanation.
pub fn explain_ltl<A>(
    formula: &LtlFormula<A>,
    fairness: &[FairnessConstraint<A>],
    fmt_atom: impl Fn(&A) -> String,
) -> String {
    let body = explain_ltl_inner(formula, &fmt_atom, false);
    if fairness.is_empty() {
        return body;
    }
    let fair_parts: Vec<String> = fairness
        .iter()
        .map(|f| match f {
            FairnessConstraint::Justice { atom } => {
                format!("infinitely often {}", fmt_atom(atom))
            }
            FairnessConstraint::Compassion { enabled, taken } => format!(
                "if infinitely often {} then infinitely often {}",
                fmt_atom(enabled),
                fmt_atom(taken)
            ),
        })
        .collect();
    format!("{body} (under fairness: {})", fair_parts.join("; "))
}

fn explain_ltl_inner<A>(
    formula: &LtlFormula<A>,
    fmt_atom: &impl Fn(&A) -> String,
    parenthesize: bool,
) -> String {
    let wrap = |s: String| {
        if parenthesize { format!("({s})") } else { s }
    };
    match formula {
        LtlFormula::True => "true".to_owned(),
        LtlFormula::False => "false".to_owned(),
        LtlFormula::Atom { atom } => fmt_atom(atom),
        LtlFormula::Not { arg } => {
            let inner = explain_ltl_inner(
                arg,
                fmt_atom,
                !matches!(
                    **arg,
                    LtlFormula::Atom { .. } | LtlFormula::True | LtlFormula::False
                ),
            );
            format!("not {inner}")
        }
        LtlFormula::And { args } => match args.as_slice() {
            [] => "true".to_owned(),
            [only] => explain_ltl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ltl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" and "))
            }
        },
        LtlFormula::Or { args } => match args.as_slice() {
            [] => "false".to_owned(),
            [only] => explain_ltl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ltl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" or "))
            }
        },
        LtlFormula::Implies { lhs, rhs } => {
            let l = explain_ltl_inner(lhs, fmt_atom, true);
            let r = explain_ltl_inner(rhs, fmt_atom, true);
            wrap(format!("if {l} then {r}"))
        }
        LtlFormula::Next { arg } => {
            let inner = explain_ltl_inner(arg, fmt_atom, false);
            wrap(format!("at the next step, {inner}"))
        }
        LtlFormula::Eventually { arg } => {
            let inner = explain_ltl_inner(arg, fmt_atom, false);
            wrap(format!("eventually {inner}"))
        }
        LtlFormula::Always { arg } => {
            let inner = explain_ltl_inner(arg, fmt_atom, false);
            wrap(format!("always {inner}"))
        }
        LtlFormula::Until { lhs, rhs } => {
            let l = explain_ltl_inner(lhs, fmt_atom, true);
            let r = explain_ltl_inner(rhs, fmt_atom, true);
            wrap(format!("{l} holds until {r}"))
        }
        LtlFormula::Release { lhs, rhs } => {
            let l = explain_ltl_inner(lhs, fmt_atom, true);
            let r = explain_ltl_inner(rhs, fmt_atom, true);
            wrap(format!("{r} holds until and including {l} (or forever)"))
        }
    }
}
