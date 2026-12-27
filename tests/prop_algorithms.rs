mod common;

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use unipn::analysis::invariants::{
    FarkasLimits, InvariantStatus, p_invariant_status, p_semiflows, t_semiflows,
};
use unipn::universal::eval_guard;
use unipn::{
    AnalysisConfig, BoolExpr, ConcreteVal, GuardResult, PorActionSig, PorSystem, Val,
    check_stuttering_refinement, explore, explore_por,
};

use common::{arb_bool_expr, arb_discrete_lpn_model};

#[derive(Clone, Debug)]
struct RandPorSystem {
    n_threads: usize,
    local_len: Vec<usize>,
    need_lock: Vec<bool>,
    lock_id: Vec<usize>,
    target_thread: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RandPorState {
    pcs: Vec<usize>,
    locks: u8,
    done_mask: u8,
}

impl PorSystem for RandPorSystem {
    type State = RandPorState;
    type Label = (u8, u8);

    fn initial(&self) -> Self::State {
        RandPorState {
            pcs: vec![0; self.n_threads],
            locks: 0,
            done_mask: 0,
        }
    }

    fn enabled(&self, s: &Self::State) -> Vec<(Self::Label, PorActionSig, Self::State)> {
        let mut out = Vec::new();
        for tid in 0..self.n_threads {
            let pc = s.pcs[tid];
            let local_end = self.local_len[tid];
            if pc < local_end {
                let mut next = s.clone();
                next.pcs[tid] += 1;
                out.push(((tid as u8, 0), PorActionSig::local(tid as u32, false), next));
            } else if self.need_lock[tid] && pc == local_end {
                let bit = 1u8 << self.lock_id[tid];
                if s.locks & bit == 0 {
                    let mut next = s.clone();
                    next.locks |= bit;
                    next.pcs[tid] += 1;
                    let mut touched = BTreeSet::new();
                    touched.insert(self.lock_id[tid] as u64);
                    out.push((
                        (tid as u8, 1),
                        PorActionSig::shared(Some(tid as u32), false, touched),
                        next,
                    ));
                }
            } else if self.need_lock[tid] && pc == local_end + 1 {
                let bit = 1u8 << self.lock_id[tid];
                let mut next = s.clone();
                next.locks &= !bit;
                next.pcs[tid] += 1;
                let is_visible = tid == self.target_thread;
                if is_visible {
                    next.done_mask |= 1u8 << tid;
                }
                let mut touched = BTreeSet::new();
                touched.insert(self.lock_id[tid] as u64);
                out.push((
                    (tid as u8, 2),
                    PorActionSig::shared(Some(tid as u32), is_visible, touched),
                    next,
                ));
            } else if !self.need_lock[tid] && pc == local_end {
                let mut next = s.clone();
                next.pcs[tid] += 1;
                let is_visible = tid == self.target_thread;
                if is_visible {
                    next.done_mask |= 1u8 << tid;
                }
                out.push((
                    (tid as u8, 3),
                    PorActionSig::local(tid as u32, is_visible),
                    next,
                ));
            }
        }
        out
    }
}

fn arb_por_system() -> impl Strategy<Value = RandPorSystem> {
    (2usize..=3).prop_flat_map(|n_threads| {
        let local_len = prop::collection::vec(0usize..=2, n_threads);
        let need_lock = prop::collection::vec(any::<bool>(), n_threads);
        let lock_id = prop::collection::vec(0usize..=1, n_threads);
        let target_thread = 0..n_threads;
        (Just(n_threads), local_len, need_lock, lock_id, target_thread).prop_map(
            |(n_threads, local_len, need_lock, lock_id, target_thread)| RandPorSystem {
                n_threads,
                local_len,
                need_lock,
                lock_id,
                target_thread,
            },
        )
    })
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn support_is_strict_subset<I: Copy + Eq + Ord>(a: &[(I, u64)], b: &[(I, u64)]) -> bool {
    let sa: BTreeSet<I> = a.iter().map(|&(i, _)| i).collect();
    let sb: BTreeSet<I> = b.iter().map(|&(i, _)| i).collect();
    sa.is_subset(&sb) && sa.len() < sb.len()
}

type SmallGraph = (usize, Vec<(usize, usize, Option<u8>, usize)>);

fn arb_small_graph() -> impl Strategy<Value = SmallGraph> {
    (2usize..=5).prop_flat_map(|n| {
        let edges = prop::collection::vec(
            (0..n, 0..n, prop::option::of(0u8..=2)),
            1..=9,
        )
        .prop_map(|list| {
            list.into_iter()
                .enumerate()
                .map(|(tag, (u, v, lbl))| (u, v, lbl, tag))
                .collect()
        });
        (Just(n), edges)
    })
}

fn strip_tags(edges: &[(usize, usize, Option<u8>, usize)]) -> Vec<(usize, usize, Option<u8>)> {
    edges.iter().map(|&(u, v, l, _)| (u, v, l)).collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn por_matches_full_deadlocks_and_visibility(sys in arb_por_system()) {
        let full = explore_por(&sys, 512, false);
        let por = explore_por(&sys, 512, true);
        if full.truncated || por.truncated {
            return Ok(());
        }

        prop_assert_eq!(por.deadlocks.is_empty(), full.deadlocks.is_empty());
        for &idx in &por.deadlocks {
            prop_assert!(sys.enabled(&por.states[idx]).is_empty());
        }

        let target_bit = 1u8 << sys.target_thread;
        let full_reaches = full.states.iter().any(|s| s.done_mask & target_bit != 0);
        let por_reaches = por.states.iter().any(|s| s.done_mask & target_bit != 0);
        prop_assert_eq!(por_reaches, full_reaches);
    }

    #[test]
    fn farkas_semiflows_algebraic_and_behavioral_soundness(model in arb_discrete_lpn_model()) {
        let limits = FarkasLimits { max_rows: 4096 };
        let Ok(p_flows) = p_semiflows(&model.net, limits) else {
            return Ok(());
        };
        let Ok(t_flows) = t_semiflows(&model.net, limits) else {
            return Ok(());
        };
        let matrix = model.net.incidence_matrix();

        for (i, flow) in p_flows.iter().enumerate() {
            prop_assert!(!flow.is_empty());
            let g = flow.entries().iter().fold(0u64, |acc, &(_, c)| {
                assert!(c > 0);
                gcd_u64(acc, c)
            });
            prop_assert_eq!(g, 1);
            for t in model.net.transition_ids() {
                let sum: i128 = flow.entries().iter().map(|&(p, y)| (y as i128) * (matrix.get(p, t) as i128)).sum();
                prop_assert_eq!(sum, 0);
            }
            for (j, other) in p_flows.iter().enumerate() {
                if i != j {
                    prop_assert!(!support_is_strict_subset(flow.entries(), other.entries()));
                }
            }
        }

        for (i, flow) in t_flows.iter().enumerate() {
            prop_assert!(!flow.is_empty());
            let g = flow.entries().iter().fold(0u64, |acc, &(_, c)| {
                assert!(c > 0);
                gcd_u64(acc, c)
            });
            prop_assert_eq!(g, 1);
            for p in model.net.place_ids() {
                let sum: i128 = flow.entries().iter().map(|&(t, x)| (x as i128) * (matrix.get(p, t) as i128)).sum();
                prop_assert_eq!(sum, 0);
            }
            for (j, other) in t_flows.iter().enumerate() {
                if i != j {
                    prop_assert!(!support_is_strict_subset(flow.entries(), other.entries()));
                }
            }
        }

        let init = model.initial_count_marking().unwrap();
        let graph = explore(&model.net, init.clone(), &AnalysisConfig {
            max_states: 512,
            ..AnalysisConfig::default()
        });
        if !graph.truncated {
            for flow in &p_flows {
                if p_invariant_status(&model.net, flow, &init) == InvariantStatus::Holds {
                    let expected = flow.weighted_sum(&init);
                    for state in &graph.states {
                        prop_assert_eq!(flow.weighted_sum(state), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn stuttering_refinement_laws_and_witness_replay(
        g1 in arb_small_graph(),
        g2 in arb_small_graph(),
        g3 in arb_small_graph(),
    ) {
        let (n1, e1) = g1;
        let (n2, e2) = g2;
        let (n3, e3) = g3;
        let s1 = strip_tags(&e1);
        let s2 = strip_tags(&e2);
        let s3 = strip_tags(&e3);

        // Reflexivity
        let refl = check_stuttering_refinement(n1, 0, &e1, n1, 0, &s1, |_| false, |_| false, |_| false, false);
        prop_assert!(refl.simulated);

        // Stutter insertion preserves mutual simulation when splitting edge 0.
        let (u, v, lbl, _) = e1[0];
        let fresh = n1;
        let mut stutter_edges = Vec::with_capacity(e1.len() + 1);
        stutter_edges.push((u, fresh, None, 0));
        stutter_edges.push((fresh, v, lbl, e1.len()));
        for &(a, b, l, tag) in &e1[1..] {
            stutter_edges.push((a, b, l, tag));
        }
        let stutter_spec = strip_tags(&stutter_edges);
        let fwd = check_stuttering_refinement(n1 + 1, 0, &stutter_edges, n1, 0, &s1, |_| false, |_| false, |_| false, false);
        let bwd = check_stuttering_refinement(n1, 0, &e1, n1 + 1, 0, &stutter_spec, |_| false, |_| false, |_| false, false);
        prop_assert!(fwd.simulated);
        prop_assert!(bwd.simulated);

        // Transitivity + witness replay
        let r12 = check_stuttering_refinement(n1, 0, &e1, n2, 0, &s2, |_| false, |_| false, |_| false, false);
        let r23 = check_stuttering_refinement(n2, 0, &e2, n3, 0, &s3, |_| false, |_| false, |_| false, false);
        let r13 = check_stuttering_refinement(n1, 0, &e1, n3, 0, &s3, |_| false, |_| false, |_| false, false);
        if r12.simulated && r23.simulated {
            prop_assert!(r13.simulated);
        }

        if let Some(w) = r12.simulation_witness {
            prop_assert_eq!(w.impl_state_path[0], 0);
            prop_assert_eq!(w.impl_state_path.len(), w.impl_edge_tags.len() + 1);
            let mut collected = Vec::new();
            for (i, &tag) in w.impl_edge_tags.iter().enumerate() {
                let edge = e1.iter().find(|e| e.3 == tag).expect("valid edge tag");
                prop_assert_eq!(edge.0, w.impl_state_path[i]);
                prop_assert_eq!(edge.1, w.impl_state_path[i + 1]);
                if let Some(lbl) = edge.2 {
                    collected.push(lbl);
                }
            }
            prop_assert_eq!(collected, w.observable_trace);
        }
    }

    #[test]
    fn expr_eval_no_panic_and_kleene_monotonicity(
        guard in arb_bool_expr(),
        x_known in prop::option::of(-4i64..=4),
        y_known in prop::option::of(-4i64..=4),
        x_fill in -4i64..=4,
        y_fill in -4i64..=4,
        z_fill in any::<bool>(),
    ) {
        let mut partial: BTreeMap<String, Val> = BTreeMap::new();
        let mut concrete: BTreeMap<String, Val> = BTreeMap::new();

        match x_known {
            Some(v) => {
                partial.insert("x".into(), Val::int(v));
                concrete.insert("x".into(), Val::int(v));
            }
            None => {
                partial.insert("x".into(), Val::Unknown);
                concrete.insert("x".into(), Val::int(x_fill));
            }
        }
        match y_known {
            Some(v) => {
                partial.insert("y".into(), Val::int(v));
                concrete.insert("y".into(), Val::int(v));
            }
            None => {
                // Intentionally leave missing in partial store to test lookup default.
                concrete.insert("y".into(), Val::int(y_fill));
            }
        }
        partial.insert("z".into(), Val::Unknown);
        concrete.insert("z".into(), Val::Concrete(ConcreteVal::Bool(z_fill)));

        let r_partial = eval_guard(&guard, &partial);
        let r_concrete = eval_guard(&guard, &concrete);
        match r_partial {
            GuardResult::True => prop_assert_eq!(r_concrete, GuardResult::True),
            GuardResult::False => prop_assert_eq!(r_concrete, GuardResult::False),
            GuardResult::Unknown => {}
        }

        // Guard against trivial unused helper warning.
        let _ = BoolExpr::True;
    }

    #[test]
    fn higher_order_matches_discrete_lpn_explore(model in arb_discrete_lpn_model()) {
        let cfg = AnalysisConfig {
            max_states: 256,
            ..AnalysisConfig::default()
        };
        let disc = model.explore_lpn(&cfg);
        let ho = model
            .explore_higher_order(&cfg, unipn::HigherOrderConfig::default())
            .expect("discrete model runs in HigherOrderNetView");
        if disc.truncated || ho.truncated {
            return Ok(());
        }
        let disc_set: BTreeSet<unipn::Marking> = disc.states.iter().cloned().collect();
        let ho_set: BTreeSet<unipn::Marking> = ho.states.iter().map(|s| s.count_marking()).collect();
        prop_assert_eq!(ho_set, disc_set);

        let disc_dead = !unipn::find_deadlocks(&disc, |m| model.net.is_deadlock(m)).is_empty();
        let ho_dead = !unipn::find_deadlocks(&ho, |s| model.net.is_deadlock(&s.marking)).is_empty();
        prop_assert_eq!(ho_dead, disc_dead);
    }

    #[test]
    fn parametric_instantiation_produces_valid_concrete_model(
        n in 1i64..=4,
        k in 1i64..=2,
        lo in 0i64..=2,
        span in 0i64..=3,
    ) {
        let mut b = unipn::UniversalBuilder::new();
        let p0 = b.add_symbolic_place("p0", unipn::UniversalPlace::labeled("P0"), unipn::Expr::param("N"));
        let p1 = b.add_marked_place("p1", unipn::UniversalPlace::labeled("P1"), 0);
        let t = b.add_timed_transition(
            "t0",
            "step",
            unipn::TimingSpec::interval(unipn::Interval::unbounded(0)).with_param_interval(
                unipn::ParamInterval {
                    lower: unipn::SymEndpoint::Expr(unipn::Expr::param("lo")),
                    lower_open: false,
                    upper: Some((unipn::SymEndpoint::Expr(unipn::Expr::param("hi")), false)),
                },
            ),
        );
        b.add_arc(
            p0,
            t,
            unipn::ArcDir::Input,
            1,
            unipn::UniversalArc::default().with_data(unipn::ArcDataSpec {
                input_patterns: vec![unipn::InputArcTerm::wildcard(unipn::Expr::param("k"))],
                ..Default::default()
            }),
        );
        b.add_output(t, p1, 1);

        let mut pspec = unipn::ParamSpec::new();
        pspec.declare("N", unipn::ColorSort::Int { domain: Some((1, 10)) }, None);
        pspec.declare("k", unipn::ColorSort::Int { domain: Some((1, 4)) }, None);
        pspec.declare("lo", unipn::ColorSort::Int { domain: Some((0, 5)) }, None);
        pspec.declare("hi", unipn::ColorSort::Int { domain: Some((0, 10)) }, None);
        let model = b.build_model().with_param_spec(pspec);

        let concrete = model
            .instantiate(&BTreeMap::from([
                ("N".to_string(), unipn::DataVal::int(n)),
                ("k".to_string(), unipn::DataVal::int(k)),
                ("lo".to_string(), unipn::DataVal::int(lo)),
                ("hi".to_string(), unipn::DataVal::int(lo + span)),
            ]))
            .expect("valid valuation must instantiate");
        prop_assert!(concrete.validate().is_ok());
        prop_assert!(!concrete.profiles.contains(unipn::ProfileFlag::Parametric));
    }
}

#[cfg(feature = "timed")]
mod timed_props {
    use super::*;
    use common::arb_timed_skeleton_model;
    use unipn::Marking;
    use unipn::analysis::find_deadlocks;
    use unipn::analysis::tpn::dbm::{Bound, Dbm};
    use unipn::analysis::tpn::{NewlyEnabled, Servers, TpnSemantics, state_class_graph};

    fn arb_bound() -> impl Strategy<Value = Bound> {
        prop_oneof![
            Just(Bound::Infinity),
            (-6i64..=6, any::<bool>()).prop_map(|(value, strict)| Bound::Finite { value, strict }),
        ]
    }

    fn arb_dbm() -> impl Strategy<Value = Dbm> {
        (2usize..=5).prop_flat_map(|n| {
            prop::collection::vec(arb_bound(), n * n).prop_map(move |entries| {
                let mut d = Dbm::new(n);
                for i in 0..n {
                    for j in 0..n {
                        if i != j {
                            d.set(i, j, entries[i * n + j]);
                        }
                    }
                }
                d
            })
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(96))]

        #[test]
        fn dbm_normalize_idempotent_and_non_negative_diagonal(mut d in arb_dbm()) {
            if d.normalize().is_err() {
                return Ok(());
            }
            // Floyd-Warshall is idempotent for satisfiable (non-empty) DBMs;
            // negative cycles keep shrinking on repeated passes.
            if d.has_negative_diagonal() {
                return Ok(());
            }
            let once = d.clone();
            prop_assert!(d.normalize().is_ok());
            prop_assert_eq!(&d, &once);
            for i in 0..d.size() {
                prop_assert!(!d.get(i, i).is_negative());
            }
        }

        #[test]
        fn timed_scg_unbounded_zero_inf_matches_discrete_explore(model in arb_timed_skeleton_model()) {
            let cfg = AnalysisConfig {
                max_states: 256,
                ..AnalysisConfig::default()
            };
            let init = model.initial_count_marking().unwrap();
            let discrete = explore(&model.net, init.clone(), &cfg);
            if discrete.truncated {
                return Ok(());
            }
            let disc_markings: BTreeSet<Marking> = discrete.states.iter().cloned().collect();
            let disc_dead = !find_deadlocks(&discrete, |m| model.net.is_deadlock(m)).is_empty();

            for newly_enabled in [NewlyEnabled::Atomic, NewlyEnabled::Intermediate] {
                let sem = TpnSemantics {
                    newly_enabled,
                    servers: Servers::Single,
                };
                let Ok(scg) = state_class_graph(&model.net, init.clone(), sem, &cfg) else {
                    continue;
                };
                if scg.truncated {
                    continue;
                }
                let scg_markings: BTreeSet<Marking> =
                    scg.states.iter().map(|c| c.marking.clone()).collect();
                let scg_dead = !find_deadlocks(&scg, |c| model.net.is_deadlock(&c.marking)).is_empty();
                prop_assert_eq!(scg_markings, disc_markings.clone());
                prop_assert_eq!(scg_dead, disc_dead);
            }
        }

        #[test]
        fn timed_higher_order_matches_state_class_graph(
            np in 2usize..=4,
            nt in 2usize..=4,
            init_toks in prop::collection::vec(0usize..=2, 4),
            intervals in prop::collection::vec((0u64..=3, 0u64..=3, any::<bool>()), 4),
            edges in prop::collection::vec((0usize..4, 0usize..4, 0u8..4), 1..=8),
        ) {
            let mut b = unipn::UniversalBuilder::new();
            let mut places = Vec::with_capacity(np);
            for &tok in init_toks.iter().take(np) {
                places.push(b.add_labeled_place(
                    format!("p{}", places.len()),
                    format!("P{}", places.len()),
                    tok,
                ));
            }
            let mut trs = Vec::with_capacity(nt);
            for (i, &(lo, span, unbounded)) in intervals.iter().take(nt).enumerate() {
                let iv = if unbounded {
                    unipn::Interval::unbounded(lo)
                } else {
                    unipn::Interval::closed(lo, lo + span)
                };
                trs.push(b.add_timed_transition(
                    format!("t{i}"),
                    format!("T{i}"),
                    unipn::TimingSpec::interval(iv),
                ));
            }
            for (p_idx, t_idx, kind) in edges {
                let p = places[p_idx % np];
                let t = trs[t_idx % nt];
                match kind {
                    0 => b.add_input(p, t, 1),
                    1 => b.add_output(t, p, 1),
                    2 => b.add_read(p, t, 1),
                    _ => b.add_inhibitor(p, t, 1),
                }
            }
            let model = b.build_model();
            let cfg = AnalysisConfig {
                max_states: 128,
                ..AnalysisConfig::default()
            };
            let init = model.initial_count_marking().unwrap();

            for newly_enabled in [NewlyEnabled::Atomic, NewlyEnabled::Intermediate] {
                let sem = TpnSemantics {
                    newly_enabled,
                    servers: Servers::Single,
                };
                let Ok(scg) = state_class_graph(&model.net, init.clone(), sem, &cfg) else {
                    continue;
                };
                if scg.truncated {
                    continue;
                }
                let ho = model
                    .explore_timed_higher_order(
                        &cfg,
                        unipn::HigherOrderConfig::default(),
                        newly_enabled,
                    )
                    .expect("timed higher-order exploration must succeed on timed LPN");
                if ho.truncated {
                    continue;
                }
                let scg_markings: BTreeSet<Marking> =
                    scg.states.iter().map(|c| c.marking.clone()).collect();
                let ho_markings: BTreeSet<Marking> =
                    ho.states.iter().map(|c| c.state.count_marking()).collect();
                let scg_dead = !find_deadlocks(&scg, |c| model.net.is_deadlock(&c.marking)).is_empty();
                let ho_dead = !find_deadlocks(&ho, |c| model.net.is_deadlock(&c.state.marking)).is_empty();
                prop_assert_eq!(ho_markings, scg_markings);
                prop_assert_eq!(ho_dead, scg_dead);
            }
        }

        #[test]
        fn timed_scg_matches_integer_time_oracle_closed_intervals(
            np in 2usize..=4,
            nt in 2usize..=4,
            init_toks in prop::collection::vec(0usize..=2, 4),
            intervals in prop::collection::vec((0u64..=3, 0u64..=2), 4),
            edges in prop::collection::vec((0usize..4, 0usize..4, 0u8..4), 1..=8),
        ) {
            use std::collections::{BTreeMap, VecDeque};
            use unipn::analysis::NetLike;

            // Build a closed-interval single-server unbounded TPN (Popova-Zeugmann domain).
            let mut b = unipn::UniversalBuilder::new();
            let mut places = Vec::with_capacity(np);
            for &tok in init_toks.iter().take(np) {
                places.push(b.add_labeled_place(
                    format!("p{}", places.len()),
                    format!("P{}", places.len()),
                    tok,
                ));
            }
            let mut bounds: Vec<(u64, u64)> = Vec::with_capacity(nt);
            let mut trs = Vec::with_capacity(nt);
            for (i, &(lo, span)) in intervals.iter().take(nt).enumerate() {
                bounds.push((lo, lo + span));
                trs.push(b.add_timed_transition(
                    format!("t{i}"),
                    format!("T{i}"),
                    unipn::TimingSpec::interval(unipn::Interval::closed(lo, lo + span)),
                ));
            }
            for (p_idx, t_idx, kind) in edges {
                let p = places[p_idx % np];
                let t = trs[t_idx % nt];
                match kind {
                    0 => b.add_input(p, t, 1),
                    1 => b.add_output(t, p, 1),
                    2 => b.add_read(p, t, 1),
                    _ => b.add_inhibitor(p, t, 1),
                }
            }
            let model = b.build_model();
            let init = model.initial_count_marking().unwrap();

            for newly_enabled in [NewlyEnabled::Atomic, NewlyEnabled::Intermediate] {
                // Independent discrete integer-time clock-age BFS oracle.
                let init_clocks: BTreeMap<usize, u64> = (0..nt)
                    .filter(|&t| model.net.structurally_enabled(&init, unipn::TransitionId(t)))
                    .map(|t| (t, 0))
                    .collect();
                let mut seen: BTreeSet<(Marking, BTreeMap<usize, u64>)> = BTreeSet::new();
                let mut queue = VecDeque::new();
                let mut oracle_markings = BTreeSet::new();
                let mut oracle_truncated = false;
                seen.insert((init.clone(), init_clocks.clone()));
                queue.push_back((init.clone(), init_clocks));
                oracle_markings.insert(init.clone());

                while let Some((m, clocks)) = queue.pop_front() {
                    if seen.len() >= 128 {
                        oracle_truncated = true;
                        break;
                    }
                    // Discrete transition firing when age >= lower bound.
                    for (&t_idx, &age) in &clocks {
                        if age >= bounds[t_idx].0 {
                            let t_id = unipn::TransitionId(t_idx);
                            let Some(next_m) = NetLike::fire(&model.net, &m, t_id) else {
                                continue;
                            };
                            let mut mem = m.clone();
                            if newly_enabled == NewlyEnabled::Intermediate {
                                model.net.consume_inputs(&mut mem, t_id);
                                model.net.apply_resets(&mut mem, t_id);
                            }
                            let mut next_clocks = BTreeMap::new();
                            for u in 0..nt {
                                let u_id = unipn::TransitionId(u);
                                if model.net.structurally_enabled(&next_m, u_id) {
                                    let persisted = u != t_idx
                                        && model.net.structurally_enabled(&mem, u_id)
                                        && clocks.contains_key(&u);
                                    let next_age = if persisted { clocks[&u] } else { 0 };
                                    next_clocks.insert(u, next_age);
                                }
                            }
                            oracle_markings.insert(next_m.clone());
                            let state = (next_m, next_clocks);
                            if seen.insert(state.clone()) {
                                queue.push_back(state);
                            }
                        }
                    }
                    // Unit time step allowed iff no enabled clock is already at its upper bound.
                    let can_tick = clocks.iter().all(|(&t_idx, &age)| age < bounds[t_idx].1);
                    if can_tick && !clocks.is_empty() {
                        let ticked: BTreeMap<usize, u64> =
                            clocks.iter().map(|(&t, &a)| (t, a + 1)).collect();
                        let state = (m, ticked);
                        if seen.insert(state.clone()) {
                            queue.push_back(state);
                        }
                    }
                }
                if oracle_truncated {
                    continue;
                }

                let cfg = AnalysisConfig {
                    max_states: 256,
                    ..AnalysisConfig::default()
                };
                let sem = TpnSemantics {
                    newly_enabled,
                    servers: Servers::Single,
                };
                let Ok(scg) = state_class_graph(&model.net, init.clone(), sem, &cfg) else {
                    continue;
                };
                if scg.truncated {
                    continue;
                }
                let scg_markings: BTreeSet<Marking> =
                    scg.states.iter().map(|c| c.marking.clone()).collect();
                prop_assert_eq!(scg_markings, oracle_markings);
            }
        }
    }
}
