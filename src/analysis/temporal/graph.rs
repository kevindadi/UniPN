use std::collections::{BTreeSet, VecDeque};

use super::ast::LassoTrace;

// ──────────────────── Internal Kripke Graph ────────────────────

/// Stutter-extended Kripke graph built from `(num_states, edges)`.
pub(super) struct KripkeGraph {
    pub(super) num_states: usize,
    /// Outgoing edges `(dst, Some(edge_tag))` for real edges, or `[(s, None)]`
    /// for sink states.
    pub(super) succ: Vec<Vec<(usize, Option<usize>)>>,
    /// Deduplicated successor state indices (always non-empty for every `s`).
    pub(super) succ_unique: Vec<Vec<usize>>,
    /// Deduplicated predecessor state indices under `succ_unique`.
    pub(super) pred_unique: Vec<Vec<usize>>,
}

impl KripkeGraph {
    pub(super) fn new(num_states: usize, edges: &[(usize, usize, usize)]) -> Self {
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

    pub(super) fn reachable_from(&self, initial: usize) -> Vec<bool> {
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
    pub(super) fn shortest_path_restricted(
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
    pub(super) fn extract_lasso_in_region(&self, start: usize, region: &[bool]) -> Option<LassoTrace> {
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

pub(super) fn reconstruct_prefix(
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
pub(super) fn tarjan_sccs(num_nodes: usize, adj: &[Vec<usize>], active: &[bool]) -> Vec<Vec<usize>> {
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
