//! Branch-pruning stuttering (weak simulation) refinement checker.
//!
//! Checks whether an implementation transition system refines a specification
//! transition system via greatest fixed-point weak simulation over observable
//! action labels `L` (with `None` denoting silent / τ steps):
//!
//! - A silent step `u --τ--> u'` in the implementation is matched by zero or
//!   more silent steps `v --τ*--> v'` in the specification with `(u', v') ∈ R`.
//! - An observable step `u --a--> u'` in the implementation is matched by
//!   `v --τ*--> v1 --a--> v2 --τ*--> v'` in the specification with `(u', v') ∈ R`.
//!
//! Branch pruning in the implementation is naturally permitted: the
//! implementation does not need to realize every branch offered by the
//! specification, only ensure every transition it *does* take is simulated.
//!
//! In addition to weak simulation and shortest distinguishing witness
//! extraction, [`check_stuttering_refinement`] detects reachable deadlocked
//! implementation states and lock-holding silent (`τ`) divergence cycles.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::Hash;

use serde::{Deserialize, Serialize};

use crate::analysis::{ActionTransition, ReachabilityGraph};
use crate::net::TransitionId;

/// Counterexample demonstrating why an implementation fails weak simulation
/// against a specification.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StutteringWitness<L> {
    pub impl_state_path: Vec<usize>,
    pub impl_edge_tags: Vec<usize>,
    pub observable_trace: Vec<L>,
    pub failed_action: Option<L>,
}

/// Witness of a silent (`tau`) divergence cycle inside a marked state region.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DivergenceWitness {
    pub prefix_states: Vec<usize>,
    pub prefix_edge_tags: Vec<usize>,
    pub cycle_states: Vec<usize>,
    pub cycle_edge_tags: Vec<usize>,
}

/// Result of branch-pruning stuttering refinement checking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StutteringResult<L> {
    pub simulated: bool,
    pub simulation_witness: Option<StutteringWitness<L>>,
    pub deadlocked_impl_states: Vec<usize>,
    pub spec_has_deadlock: bool,
    pub tau_divergences: Vec<DivergenceWitness>,
}

/// Check branch-pruning stuttering (weak simulation) refinement between an
/// implementation graph and a specification graph.
///
/// - `impl_edges`: `(src, dst, label_opt, edge_tag)`
/// - `spec_edges`: `(src, dst, label_opt)`
#[allow(clippy::too_many_arguments)]
pub fn check_stuttering_refinement<L: Clone + Eq + Hash>(
    impl_num_states: usize,
    impl_initial: usize,
    impl_edges: &[(usize, usize, Option<L>, usize)],
    spec_num_states: usize,
    spec_initial: usize,
    spec_edges: &[(usize, usize, Option<L>)],
    impl_deadlock: impl Fn(usize) -> bool,
    spec_deadlock: impl Fn(usize) -> bool,
    impl_divergence_state: impl Fn(usize) -> bool,
    spec_has_tau_divergence: bool,
) -> StutteringResult<L> {
    if impl_num_states == 0
        || impl_initial >= impl_num_states
        || spec_num_states == 0
        || spec_initial >= spec_num_states
    {
        return StutteringResult {
            simulated: false,
            simulation_witness: None,
            deadlocked_impl_states: Vec::new(),
            spec_has_deadlock: false,
            tau_divergences: Vec::new(),
        };
    }

    // Intern action labels into dense `usize` IDs.
    let mut labels: Vec<L> = Vec::new();
    let mut label_to_id: HashMap<L, usize> = HashMap::new();
    let mut intern_label = |l: &L| -> usize {
        if let Some(&id) = label_to_id.get(l) {
            return id;
        }
        let id = labels.len();
        label_to_id.insert(l.clone(), id);
        labels.push(l.clone());
        id
    };

    // Build adjacency for impl and spec (interned labels).
    let mut impl_raw_adj: Vec<Vec<(usize, Option<usize>, usize)>> =
        vec![Vec::new(); impl_num_states];
    for (src, dst, lbl_opt, tag) in impl_edges {
        if *src < impl_num_states && *dst < impl_num_states {
            let lbl_id = lbl_opt.as_ref().map(&mut intern_label);
            impl_raw_adj[*src].push((*dst, lbl_id, *tag));
        }
    }

    let mut spec_raw_adj: Vec<Vec<(usize, Option<usize>)>> = vec![Vec::new(); spec_num_states];
    for (src, dst, lbl_opt) in spec_edges {
        if *src < spec_num_states && *dst < spec_num_states {
            let lbl_id = lbl_opt.as_ref().map(&mut intern_label);
            spec_raw_adj[*src].push((*dst, lbl_id));
        }
    }

    // 1. Reachability in impl (preserving BFS parent links for prefix extraction).
    let mut impl_orig_to_compact: Vec<Option<usize>> = vec![None; impl_num_states];
    let mut impl_compact_to_orig: Vec<usize> = Vec::new();
    let mut impl_bfs_parent: Vec<Option<(usize, Option<usize>, usize)>> = Vec::new();
    {
        let mut q = VecDeque::new();
        impl_orig_to_compact[impl_initial] = Some(0);
        impl_compact_to_orig.push(impl_initial);
        impl_bfs_parent.push(None);
        q.push_back(0usize);
        while let Some(u_c) = q.pop_front() {
            let u_orig = impl_compact_to_orig[u_c];
            for &(v_orig, lbl_id, tag) in &impl_raw_adj[u_orig] {
                if impl_orig_to_compact[v_orig].is_none() {
                    let v_c = impl_compact_to_orig.len();
                    impl_orig_to_compact[v_orig] = Some(v_c);
                    impl_compact_to_orig.push(v_orig);
                    impl_bfs_parent.push(Some((u_c, lbl_id, tag)));
                    q.push_back(v_c);
                }
            }
        }
    }
    let r_impl = impl_compact_to_orig.len();

    // 2. Reachability in spec.
    let mut spec_orig_to_compact: Vec<Option<usize>> = vec![None; spec_num_states];
    let mut spec_compact_to_orig: Vec<usize> = Vec::new();
    {
        let mut q = VecDeque::new();
        spec_orig_to_compact[spec_initial] = Some(0);
        spec_compact_to_orig.push(spec_initial);
        q.push_back(0usize);
        while let Some(v_c) = q.pop_front() {
            let v_orig = spec_compact_to_orig[v_c];
            for &(w_orig, _) in &spec_raw_adj[v_orig] {
                if spec_orig_to_compact[w_orig].is_none() {
                    let w_c = spec_compact_to_orig.len();
                    spec_orig_to_compact[w_orig] = Some(w_c);
                    spec_compact_to_orig.push(w_orig);
                    q.push_back(w_c);
                }
            }
        }
    }
    let r_spec = spec_compact_to_orig.len();

    // 3. Deadlock states in reachable impl and spec.
    let mut deadlocked_impl_states: Vec<usize> = impl_compact_to_orig
        .iter()
        .copied()
        .filter(|&s| impl_deadlock(s))
        .collect();
    deadlocked_impl_states.sort_unstable();

    let spec_has_deadlock = spec_compact_to_orig.iter().copied().any(spec_deadlock);

    // Build compact adjacency tables.
    let mut impl_adj: Vec<Vec<(usize, Option<usize>, usize)>> = vec![Vec::new(); r_impl];
    let mut impl_adj_unique: Vec<Vec<(usize, Option<usize>)>> = vec![Vec::new(); r_impl];
    for u_c in 0..r_impl {
        let u_orig = impl_compact_to_orig[u_c];
        let mut seen = BTreeSet::new();
        for &(v_orig, lbl_id, tag) in &impl_raw_adj[u_orig] {
            if let Some(v_c) = impl_orig_to_compact[v_orig] {
                impl_adj[u_c].push((v_c, lbl_id, tag));
                if seen.insert((v_c, lbl_id)) {
                    impl_adj_unique[u_c].push((v_c, lbl_id));
                }
            }
        }
    }

    let mut spec_tau_adj: Vec<Vec<usize>> = vec![Vec::new(); r_spec];
    let mut spec_obs_adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); r_spec];
    for v_c in 0..r_spec {
        let v_orig = spec_compact_to_orig[v_c];
        for &(w_orig, lbl_opt) in &spec_raw_adj[v_orig] {
            if let Some(w_c) = spec_orig_to_compact[w_orig] {
                match lbl_opt {
                    None => spec_tau_adj[v_c].push(w_c),
                    Some(lbl) => spec_obs_adj[v_c].push((lbl, w_c)),
                }
            }
        }
    }

    // 4. Precompute spec `τ*` closures and weak observable transitions `τ* a τ*`.
    let spec_tau_star: Vec<Vec<usize>> = (0..r_spec)
        .map(|v| tau_closure(v, r_spec, &spec_tau_adj))
        .collect();

    let mut spec_weak_step: Vec<HashMap<usize, Vec<usize>>> = vec![HashMap::new(); r_spec];
    for v in 0..r_spec {
        let mut by_lbl: HashMap<usize, BTreeSet<usize>> = HashMap::new();
        for &v1 in &spec_tau_star[v] {
            for &(lbl, v2) in &spec_obs_adj[v1] {
                let entry = by_lbl.entry(lbl).or_default();
                for &v3 in &spec_tau_star[v2] {
                    entry.insert(v3);
                }
            }
        }
        for (lbl, targets) in by_lbl {
            spec_weak_step[v].insert(lbl, targets.into_iter().collect());
        }
    }

    // 5. Greatest fixed-point weak simulation `R ⊆ S_impl × S_spec` (synchronous Jacobi rounds).
    let mut sim = vec![true; r_impl * r_spec];
    let mut elim_round = vec![0usize; r_impl * r_spec];
    let mut round = 0usize;
    loop {
        round += 1;
        let prev_sim = sim.clone();
        let mut changed = false;
        for (u, adj_u) in impl_adj_unique.iter().enumerate() {
            let row = u * r_spec;
            for v in 0..r_spec {
                if !prev_sim[row + v] {
                    continue;
                }
                let mut ok = true;
                for &(u_next, lbl_opt) in adj_u {
                    let next_row = u_next * r_spec;
                    let matched = match lbl_opt {
                        None => spec_tau_star[v]
                            .iter()
                            .any(|&v_next| prev_sim[next_row + v_next]),
                        Some(lbl) => spec_weak_step[v].get(&lbl).is_some_and(|targets| {
                            targets.iter().any(|&v_next| prev_sim[next_row + v_next])
                        }),
                    };
                    if !matched {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    sim[row + v] = false;
                    elim_round[row + v] = round;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Check if `(impl_initial, v)` is in `R` for `v = spec_initial` or any
    // `τ`-reachable spec state from `spec_initial`.
    let simulated = spec_tau_star[0].iter().any(|&v| sim[v]);

    let simulation_witness = if simulated {
        None
    } else {
        Some(extract_distinguishing_witness(
            &impl_compact_to_orig,
            &impl_adj,
            &spec_tau_star,
            &spec_weak_step,
            &sim,
            &elim_round,
            r_spec,
            &labels,
        ))
    };

    // 6. Silent divergence check: reachable `tau`-cycles inside marked divergence states.
    let tau_divergences = if spec_has_tau_divergence {
        Vec::new()
    } else {
        find_tau_divergences(
            &impl_compact_to_orig,
            &impl_adj,
            &impl_bfs_parent,
            &impl_divergence_state,
        )
    };

    StutteringResult {
        simulated,
        simulation_witness,
        deadlocked_impl_states,
        spec_has_deadlock,
        tau_divergences,
    }
}

/// Convenience wrapper checking branch-pruning stuttering refinement directly
/// between two [`ReachabilityGraph`]s.
///
/// Edge tags in witnesses are `TransitionId::index()`.
#[allow(clippy::too_many_arguments)]
pub fn check_net_refinement<S1, A1, S2, A2, L>(
    impl_graph: &ReachabilityGraph<S1, A1>,
    spec_graph: &ReachabilityGraph<S2, A2>,
    impl_label: impl Fn(TransitionId) -> Option<L>,
    spec_label: impl Fn(TransitionId) -> Option<L>,
    impl_deadlock: impl Fn(&S1) -> bool,
    spec_deadlock: impl Fn(&S2) -> bool,
    impl_divergence_state: impl Fn(&S1) -> bool,
    spec_divergence_state: impl Fn(&S2) -> bool,
) -> StutteringResult<L>
where
    A1: ActionTransition,
    A2: ActionTransition,
    L: Clone + Eq + Hash,
{
    let impl_edges: Vec<(usize, usize, Option<L>, usize)> = impl_graph
        .edges
        .iter()
        .map(|(src, dst, a)| {
            let t = a.transition_id();
            (*src, *dst, impl_label(t), t.index())
        })
        .collect();
    let spec_edges: Vec<(usize, usize, Option<L>)> = spec_graph
        .edges
        .iter()
        .map(|(src, dst, a)| (*src, *dst, spec_label(a.transition_id())))
        .collect();

    let spec_has_tau_divergence = has_reachable_tau_cycle(
        spec_graph.states.len(),
        spec_graph.initial,
        &spec_edges,
        |s| spec_divergence_state(&spec_graph.states[s]),
    );

    let mut impl_blocked = vec![false; impl_graph.states.len()];
    for &b in &impl_graph.blocked {
        if b < impl_blocked.len() {
            impl_blocked[b] = true;
        }
    }
    let mut spec_blocked = vec![false; spec_graph.states.len()];
    for &b in &spec_graph.blocked {
        if b < spec_blocked.len() {
            spec_blocked[b] = true;
        }
    }

    check_stuttering_refinement(
        impl_graph.states.len(),
        impl_graph.initial,
        &impl_edges,
        spec_graph.states.len(),
        spec_graph.initial,
        &spec_edges,
        |s| impl_blocked[s] && impl_deadlock(&impl_graph.states[s]),
        |s| spec_blocked[s] && spec_deadlock(&spec_graph.states[s]),
        |s| impl_divergence_state(&impl_graph.states[s]),
        spec_has_tau_divergence,
    )
}

// ──────────────────── Helpers ────────────────────

fn tau_closure(start: usize, n: usize, tau_adj: &[Vec<usize>]) -> Vec<usize> {
    let mut visited = vec![false; n];
    let mut q = VecDeque::from([start]);
    visited[start] = true;
    let mut out = vec![start];
    while let Some(u) = q.pop_front() {
        for &v in &tau_adj[u] {
            if !visited[v] {
                visited[v] = true;
                out.push(v);
                q.push_back(v);
            }
        }
    }
    out.sort_unstable();
    out
}

/// Extract a shortest distinguishing witness when weak simulation fails.
///
/// First runs a belief-state BFS over `(u, V)` to find the shortest observable
/// trace violation (where the implementation performs an action `a` that no
/// candidate spec state in `V` can weakly match). If the failure is purely
/// branching-time (every trace of impl is a trace of spec, yet weak simulation
/// fails), walks down the greatest-fixed-point elimination rounds to emit a
/// concrete distinguishing path.
#[allow(clippy::too_many_arguments)]
fn extract_distinguishing_witness<L: Clone>(
    impl_compact_to_orig: &[usize],
    impl_adj: &[Vec<(usize, Option<usize>, usize)>],
    spec_tau_star: &[Vec<usize>],
    spec_weak_step: &[HashMap<usize, Vec<usize>>],
    sim: &[bool],
    elim_round: &[usize],
    r_spec: usize,
    labels: &[L],
) -> StutteringWitness<L> {
    const MAX_BELIEF_STATES: usize = 50_000;

    // 1. Shortest trace counterexample via belief-state BFS.
    let init_belief = spec_tau_star[0].clone();
    let mut visited: HashSet<(usize, Vec<usize>)> = HashSet::new();
    let mut nodes: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut parents: Vec<Option<(usize, Option<usize>, usize)>> = Vec::new();
    let mut queue: VecDeque<usize> = VecDeque::new();

    visited.insert((0, init_belief.clone()));
    nodes.push((0, init_belief));
    parents.push(None);
    queue.push_back(0);

    while let Some(nid) = queue.pop_front() {
        let u = nodes[nid].0;
        let belief = nodes[nid].1.clone();

        for &(u_next, lbl_opt, edge_tag) in &impl_adj[u] {
            let next_belief: Vec<usize> = match lbl_opt {
                None => belief.clone(),
                Some(lbl) => {
                    let mut set = BTreeSet::new();
                    for &v in &belief {
                        if let Some(targets) = spec_weak_step[v].get(&lbl) {
                            for &t in targets {
                                set.insert(t);
                            }
                        }
                    }
                    set.into_iter().collect()
                }
            };

            if next_belief.is_empty() {
                return build_witness_from_belief_chain(
                    nid,
                    u_next,
                    lbl_opt,
                    edge_tag,
                    &nodes,
                    &parents,
                    impl_compact_to_orig,
                    labels,
                );
            }

            if nodes.len() < MAX_BELIEF_STATES && visited.insert((u_next, next_belief.clone())) {
                let child = nodes.len();
                nodes.push((u_next, next_belief));
                parents.push(Some((nid, lbl_opt, edge_tag)));
                queue.push_back(child);
            }
        }
    }

    // 2. Pure branching-time fallback: walk down `elim_round` from `(0, 0)`.
    let mut state_path = vec![impl_compact_to_orig[0]];
    let mut edge_tags = Vec::new();
    let mut obs_trace = Vec::new();
    let mut failed_action = None;

    let mut cur_u = 0usize;
    let mut cur_v = 0usize;
    let mut guard = 0usize;
    let max_steps = impl_compact_to_orig
        .len()
        .saturating_mul(r_spec)
        .saturating_add(1);

    while guard < max_steps && !sim[cur_u * r_spec + cur_v] {
        guard += 1;
        let cur_round = elim_round[cur_u * r_spec + cur_v];

        // Find an outgoing edge of `cur_u` that refutes `cur_v`.
        let mut chosen: Option<(usize, Option<usize>, usize, Option<usize>)> = None;
        for &(u_next, lbl_opt, edge_tag) in &impl_adj[cur_u] {
            let targets: &[usize] = match lbl_opt {
                None => &spec_tau_star[cur_v],
                Some(lbl) => spec_weak_step[cur_v]
                    .get(&lbl)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
            };
            if targets.is_empty() {
                chosen = Some((u_next, lbl_opt, edge_tag, None));
                break;
            }
            if targets.iter().all(|&v_next| {
                let idx = u_next * r_spec + v_next;
                !sim[idx] && elim_round[idx] < cur_round
            }) {
                // Pick the hardest-to-refute target (highest remaining elim_round).
                let next_v = *targets
                    .iter()
                    .max_by_key(|&&v_next| elim_round[u_next * r_spec + v_next])
                    .unwrap();
                chosen = Some((u_next, lbl_opt, edge_tag, Some(next_v)));
                break;
            }
        }

        let Some((u_next, lbl_opt, edge_tag, next_v_opt)) = chosen else {
            break;
        };

        state_path.push(impl_compact_to_orig[u_next]);
        edge_tags.push(edge_tag);
        if let Some(lbl) = lbl_opt {
            obs_trace.push(labels[lbl].clone());
            failed_action = Some(labels[lbl].clone());
        } else {
            failed_action = None;
        }

        cur_u = u_next;
        match next_v_opt {
            Some(v_next) => cur_v = v_next,
            None => break,
        }
    }

    StutteringWitness {
        impl_state_path: state_path,
        impl_edge_tags: edge_tags,
        observable_trace: obs_trace,
        failed_action,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_witness_from_belief_chain<L: Clone>(
    parent_nid: usize,
    final_u: usize,
    final_lbl: Option<usize>,
    final_tag: usize,
    nodes: &[(usize, Vec<usize>)],
    parents: &[Option<(usize, Option<usize>, usize)>],
    impl_compact_to_orig: &[usize],
    labels: &[L],
) -> StutteringWitness<L> {
    let mut rev_states = vec![impl_compact_to_orig[final_u]];
    let mut rev_tags = vec![final_tag];
    let mut rev_obs: Vec<L> = Vec::new();
    let failed_action = final_lbl.map(|id| labels[id].clone());
    if let Some(lbl) = final_lbl {
        rev_obs.push(labels[lbl].clone());
    }

    let mut cur = parent_nid;
    rev_states.push(impl_compact_to_orig[nodes[cur].0]);
    while let Some((prev, lbl_opt, tag)) = parents[cur] {
        rev_tags.push(tag);
        if let Some(lbl) = lbl_opt {
            rev_obs.push(labels[lbl].clone());
        }
        cur = prev;
        rev_states.push(impl_compact_to_orig[nodes[cur].0]);
    }

    rev_states.reverse();
    rev_tags.reverse();
    rev_obs.reverse();

    StutteringWitness {
        impl_state_path: rev_states,
        impl_edge_tags: rev_tags,
        observable_trace: rev_obs,
        failed_action,
    }
}

// ──────────────────── Lock-Holding τ-Divergence Detection ────────────────────

fn find_tau_divergences(
    impl_compact_to_orig: &[usize],
    impl_adj: &[Vec<(usize, Option<usize>, usize)>],
    impl_bfs_parent: &[Option<(usize, Option<usize>, usize)>],
    impl_divergence_state: &impl Fn(usize) -> bool,
) -> Vec<DivergenceWitness> {
    let n = impl_compact_to_orig.len();
    let mut tau_edges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    let mut tau_adj_unique: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut active = vec![false; n];

    for u in 0..n {
        if impl_divergence_state(impl_compact_to_orig[u]) {
            active[u] = true;
        }
    }

    for u in 0..n {
        if !active[u] {
            continue;
        }
        let mut seen = BTreeSet::new();
        for &(v, lbl_opt, tag) in &impl_adj[u] {
            if lbl_opt.is_none() && active[v] {
                tau_edges[u].push((v, tag));
                if seen.insert(v) {
                    tau_adj_unique[u].push(v);
                }
            }
        }
    }

    let sccs = tarjan_sccs(n, &tau_adj_unique, &active);
    let mut witnesses = Vec::new();

    for comp in sccs {
        let nontrivial =
            comp.len() > 1 || (comp.len() == 1 && tau_adj_unique[comp[0]].contains(&comp[0]));
        if !nontrivial {
            continue;
        }

        let mut in_scc = vec![false; n];
        for &u in &comp {
            in_scc[u] = true;
        }

        // Earliest-discovered BFS state in `comp` gives the shortest prefix.
        let entry = *comp.iter().min().unwrap();

        let mut prefix_c = vec![entry];
        let mut prefix_edge_tags = Vec::new();
        let mut cur = entry;
        while let Some((p, _, tag)) = impl_bfs_parent[cur] {
            prefix_c.push(p);
            prefix_edge_tags.push(tag);
            cur = p;
        }
        prefix_c.reverse();
        prefix_edge_tags.reverse();
        let prefix_states: Vec<usize> = prefix_c.iter().map(|&c| impl_compact_to_orig[c]).collect();

        if let Some((cycle_c, cycle_edge_tags)) = shortest_tau_cycle(entry, &in_scc, &tau_edges) {
            let cycle_states: Vec<usize> = cycle_c
                .into_iter()
                .map(|c| impl_compact_to_orig[c])
                .collect();
            witnesses.push(DivergenceWitness {
                prefix_states,
                prefix_edge_tags,
                cycle_states,
                cycle_edge_tags,
            });
        }
    }

    witnesses
}

fn has_reachable_tau_cycle<L>(
    num_states: usize,
    initial: usize,
    edges: &[(usize, usize, Option<L>)],
    in_region: impl Fn(usize) -> bool,
) -> bool {
    if num_states == 0 || initial >= num_states {
        return false;
    }
    let mut full_adj: Vec<Vec<usize>> = vec![Vec::new(); num_states];
    let mut tau_adj: Vec<Vec<usize>> = vec![Vec::new(); num_states];
    for (src, dst, lbl_opt) in edges {
        if *src < num_states && *dst < num_states {
            full_adj[*src].push(*dst);
            if lbl_opt.is_none() {
                tau_adj[*src].push(*dst);
            }
        }
    }

    let mut reachable = vec![false; num_states];
    let mut q = VecDeque::from([initial]);
    reachable[initial] = true;
    while let Some(u) = q.pop_front() {
        for &v in &full_adj[u] {
            if !reachable[v] {
                reachable[v] = true;
                q.push_back(v);
            }
        }
    }

    let active: Vec<bool> = (0..num_states)
        .map(|s| reachable[s] && in_region(s))
        .collect();
    let sccs = tarjan_sccs(num_states, &tau_adj, &active);
    sccs.into_iter()
        .any(|comp| comp.len() > 1 || (comp.len() == 1 && tau_adj[comp[0]].contains(&comp[0])))
}

fn shortest_tau_cycle(
    entry: usize,
    in_scc: &[bool],
    tau_edges: &[Vec<(usize, usize)>],
) -> Option<(Vec<usize>, Vec<usize>)> {
    for &(v, tag) in &tau_edges[entry] {
        if v == entry {
            return Some((vec![entry], vec![tag]));
        }
    }

    let n = in_scc.len();
    let mut visited = vec![false; n];
    let mut parent: Vec<Option<(usize, usize)>> = vec![None; n];
    let mut q = VecDeque::new();

    for &(v, tag) in &tau_edges[entry] {
        if in_scc[v] && !visited[v] {
            visited[v] = true;
            parent[v] = Some((entry, tag));
            q.push_back(v);
        }
    }

    while let Some(u) = q.pop_front() {
        for &(v, tag) in &tau_edges[u] {
            if v == entry {
                let mut states = vec![u];
                let mut tags = vec![tag];
                let mut cur = u;
                while cur != entry {
                    let (p, p_tag) = parent[cur]?;
                    states.push(p);
                    tags.push(p_tag);
                    cur = p;
                }
                states.reverse();
                tags.reverse();
                return Some((states, tags));
            }
            if in_scc[v] && !visited[v] {
                visited[v] = true;
                parent[v] = Some((u, tag));
                q.push_back(v);
            }
        }
    }
    None
}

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
