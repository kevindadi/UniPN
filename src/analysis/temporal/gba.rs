use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use super::ast::LassoTrace;
use super::graph::{KripkeGraph, tarjan_sccs};
use super::ltl::{FairnessEval, Nnf};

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

pub(super) struct SubfTable {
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

pub(super) struct Gba {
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
    pub(super) fn from_nnf(nnf: &Nnf) -> Self {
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

pub(super) fn find_accepting_lasso_for_nnf(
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

pub(super) fn find_fair_accepting_scc(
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

pub(super) fn reconstruct_fair_lasso(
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

