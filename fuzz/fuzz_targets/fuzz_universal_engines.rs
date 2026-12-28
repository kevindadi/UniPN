#![no_main]

use std::collections::{BTreeMap, BTreeSet, HashSet};

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use unipn::analysis::invariants::{FarkasLimits, p_semiflows, t_semiflows};
use unipn::analysis::tpn::{NewlyEnabled, TpnSemantics, state_class_graph};
use unipn::{
    AnalysisConfig, ArcDataSpec, ArcDir, BackendVerdict, BoolExpr, BoundedCapacity,
    BuiltinHigherOrderBackend, BuiltinLpnBackend, CapacityPolicy, CmpOp, ColorSort, DataStoreSpec,
    DataVal, DataVarIndependence, DuplicateSilentTransitionRule, Expr, ExternalCodec,
    HigherOrderConfig, IndependenceAmpleSelector, InputArcTerm, Interval, JsonCodec, Op,
    PInvariantProver, ParamInterval, ParamSpec, PnBackend, PorExplorer, PorPreservation,
    PreservedSet, PriorityIndependence, QuerySpec, ReductionPipeline, StateExplorer,
    StructuralArcIndependence, StructuralProperty, StructuralProver, StructuralVerdict,
    SymEndpoint, TimingSpec, TokenBag, TokenInit, TokenOutputTerm,
    UnionIndependence, UniversalArcExt, UniversalBuilder, UniversalPlaceExt,
    UniversalTransitionExt, VarUpdate,
};

#[derive(Arbitrary, Debug)]
struct FuzzPlace {
    tokens: u8,
    cap: Option<u8>,
    clamp: bool,
    init_kind: u8,
    colored: bool,
    allowed_terminal: bool,
}

#[derive(Arbitrary, Debug)]
struct FuzzTrans {
    priority: i8,
    has_timing: bool,
    iv_kind: u8,
    lo: u8,
    span: u8,
    param_iv: bool,
    guard_kind: u8,
    update_kind: u8,
    silent: bool,
}

#[derive(Arbitrary, Debug)]
struct FuzzArc {
    place: u8,
    transition: u8,
    dir: u8,
    bcast_to: u8,
    weight: u8,
    inscr_kind: u8,
}

#[derive(Arbitrary, Debug)]
struct FuzzModelSpec {
    parametric: bool,
    param_val: u8,
    use_data_store: bool,
    v0_init: i8,
    v1_init: i8,
    places: Vec<FuzzPlace>,
    transitions: Vec<FuzzTrans>,
    arcs: Vec<FuzzArc>,
}

fn make_interval(kind: u8, lo_raw: u8, span_raw: u8) -> Interval {
    let lo = (lo_raw % 4) as u64;
    let span = ((span_raw % 3) + 1) as u64;
    match kind % 4 {
        0 => Interval::closed(lo, lo + (span_raw % 3) as u64),
        1 => Interval::left_open(lo, lo + span),
        2 => Interval::right_open(lo, lo + span),
        _ => Interval::unbounded(lo),
    }
}

fn make_guard(kind: u8) -> Option<BoolExpr> {
    match kind % 5 {
        0 => None,
        1 => Some(BoolExpr::Cmp {
            op: CmpOp::Lt,
            lhs: Box::new(Expr::var("v0")),
            rhs: Box::new(Expr::const_int(2)),
        }),
        2 => Some(BoolExpr::Cmp {
            op: CmpOp::Eq,
            lhs: Box::new(Expr::var("v1")),
            rhs: Box::new(Expr::const_int(0)),
        }),
        3 => Some(BoolExpr::And(
            Box::new(BoolExpr::Cmp {
                op: CmpOp::Ge,
                lhs: Box::new(Expr::var("v0")),
                rhs: Box::new(Expr::const_int(-2)),
            }),
            Box::new(BoolExpr::Not(Box::new(BoolExpr::Cmp {
                op: CmpOp::Eq,
                lhs: Box::new(Expr::var("v1")),
                rhs: Box::new(Expr::const_int(2)),
            }))),
        )),
        _ => Some(BoolExpr::True),
    }
}

fn make_update(kind: u8) -> Option<VarUpdate> {
    match kind % 4 {
        0 => None,
        1 => Some(
            [(
                "v0".to_string(),
                Expr::BinOp {
                    op: Op::Add,
                    lhs: Box::new(Expr::var("v0")),
                    rhs: Box::new(Expr::const_int(1)),
                },
            )]
            .into_iter()
            .collect(),
        ),
        2 => Some(
            [("v1".to_string(), Expr::const_int(1))]
                .into_iter()
                .collect(),
        ),
        _ => Some(
            [
                ("v0".to_string(), Expr::var("v1")),
                ("v1".to_string(), Expr::const_int(0)),
            ]
            .into_iter()
            .collect(),
        ),
    }
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(spec) = FuzzModelSpec::arbitrary(&mut u) else {
        return;
    };

    let np = (spec.places.len() % 5) + 1;
    let nt = (spec.transitions.len() % 4) + 1;
    let mut b = UniversalBuilder::new();
    let mut places = Vec::with_capacity(np);
    let mut place_colored = Vec::with_capacity(np);
    let mut allowed_places = BTreeSet::new();

    for i in 0..np {
        let pspec = spec.places.get(i);
        let tok = pspec.map_or(0, |p| (p.tokens % 4) as usize);
        let cap = pspec
            .and_then(|p| p.cap)
            .map(|c| ((c % 4) + 1) as usize);
        let policy = if pspec.is_some_and(|p| p.clamp) {
            CapacityPolicy::Clamp
        } else {
            CapacityPolicy::Reject
        };
        let is_colored = pspec.is_some_and(|p| p.colored);
        let init_kind = pspec.map_or(0, |p| p.init_kind % 3);

        let (ext, init) = if spec.parametric && init_kind == 2 {
            (UniversalPlaceExt::default(), TokenInit::Symbolic(Expr::param("P")))
        } else if is_colored {
            let bag_vals: Vec<DataVal> = (0..tok)
                .map(|k| DataVal::int(((i + k) % 5) as i64))
                .collect();
            (
                UniversalPlaceExt::default().with_color_sort(ColorSort::Int {
                    domain: Some((0, 4)),
                }),
                TokenInit::Bag(TokenBag::from_tokens(bag_vals)),
            )
        } else {
            (UniversalPlaceExt::default(), TokenInit::Count(tok))
        };

        let pid = b.add_place_with(
            format!("p{i}"),
            format!("P{i}"),
            BoundedCapacity::new(cap, policy),
            ext,
            init,
        );
        if pspec.is_some_and(|p| p.allowed_terminal) {
            allowed_places.insert(pid);
        }
        places.push(pid);
        place_colored.push(is_colored && !(spec.parametric && init_kind == 2));
    }

    let mut trs = Vec::with_capacity(nt);
    for i in 0..nt {
        let tspec = spec.transitions.get(i);
        let prio = tspec.map_or(0, |t| (t.priority % 4) as i32);
        let timing = if tspec.is_some_and(|t| t.has_timing) {
            let ts = tspec.unwrap();
            let iv = make_interval(ts.iv_kind, ts.lo, ts.span);
            let mut spec_t = TimingSpec::interval(iv);
            if spec.parametric && ts.param_iv {
                let lo = (ts.lo % 3) as i64;
                spec_t = spec_t.with_param_interval(ParamInterval {
                    lower: SymEndpoint::Expr(Expr::const_int(lo)),
                    lower_open: false,
                    upper: Some((
                        SymEndpoint::Expr(Expr::BinOp {
                            op: Op::Add,
                            lhs: Box::new(Expr::const_int(lo)),
                            rhs: Box::new(Expr::param("P")),
                        }),
                        false,
                    )),
                });
            }
            Some(spec_t)
        } else {
            None
        };
        let guard = tspec.and_then(|t| make_guard(t.guard_kind));
        let update = tspec.and_then(|t| make_update(t.update_kind));
        let label = if tspec.is_some_and(|t| t.silent) {
            String::new()
        } else {
            format!("T{i}")
        };
        trs.push(b.add_transition_with(
            format!("t{i}"),
            label,
            prio,
            timing,
            guard,
            update,
            UniversalTransitionExt::default(),
        ));
    }

    let mut seen_bcast = BTreeSet::new();
    for arc in spec.arcs.iter().take(12) {
        let p_idx = (arc.place as usize) % np;
        let p = places[p_idx];
        let t = trs[(arc.transition as usize) % nt];
        let dir = match arc.dir % 6 {
            0 => ArcDir::Input,
            1 => ArcDir::Output,
            2 => ArcDir::Read,
            3 => ArcDir::Inhibitor,
            4 => ArcDir::Reset,
            _ => {
                if !seen_bcast.insert((t, p)) {
                    continue;
                }
                ArcDir::Broadcast {
                    to: places[(arc.bcast_to as usize) % np],
                }
            }
        };
        let weight = if matches!(dir, ArcDir::Reset | ArcDir::Broadcast { .. }) {
            1
        } else {
            ((arc.weight % 3) + 1) as usize
        };
        let inscr = match (dir, arc.inscr_kind % 5) {
            (ArcDir::Input | ArcDir::Read, 1) => Some(ArcDataSpec {
                input_patterns: vec![InputArcTerm::bind("x")],
                ..Default::default()
            }),
            (ArcDir::Input | ArcDir::Read, 2) => Some(ArcDataSpec {
                input_patterns: vec![InputArcTerm::wildcard(Expr::const_int(1))],
                ..Default::default()
            }),
            (ArcDir::Output, 3) => {
                let expr = if place_colored[p_idx] {
                    Expr::const_int((arc.weight % 5) as i64)
                } else {
                    Expr::const_int(1)
                };
                Some(ArcDataSpec {
                    output_terms: vec![TokenOutputTerm::single(expr)],
                    ..Default::default()
                })
            }
            (ArcDir::Input | ArcDir::Output | ArcDir::Read, 4) => Some(ArcDataSpec {
                drop_vars: vec!["v1".to_string()],
                havoc_vars: vec!["v0".to_string()],
                ..Default::default()
            }),
            _ => None,
        };
        b.add_arc_with(
            p,
            t,
            dir,
            weight,
            None,
            inscr,
            UniversalArcExt::default(),
        );
    }

    let mut model = b.build_model();
    if spec.use_data_store {
        let mut store = DataStoreSpec::new();
        let v0 = ((spec.v0_init.rem_euclid(7)) - 3) as i64;
        let v1 = ((spec.v1_init.rem_euclid(7)) - 3) as i64;
        store.init_vars.insert("v0".to_string(), DataVal::int(v0));
        store.init_vars.insert("v1".to_string(), DataVal::int(v1));
        store.domains.insert("v0".to_string(), (-3, 3));
        store.domains.insert("v1".to_string(), (-3, 3));
        model = model.with_data_store(store);
    }
    if spec.parametric {
        let mut pspec = ParamSpec::new();
        pspec.declare("P", ColorSort::Int { domain: Some((1, 3)) }, None);
        model = model.with_param_spec(pspec);
    }
    assert!(model.validate().is_ok());

    let concrete = if spec.parametric {
        let p_val = ((spec.param_val % 3) + 1) as i64;
        let val_map = BTreeMap::from([("P".to_string(), DataVal::int(p_val))]);
        let inst = model
            .instantiate(&val_map)
            .expect("valid parametric model must instantiate");
        assert!(inst.validate().is_ok());
        assert!(!inst.profiles.has_parametric());
        inst
    } else {
        model
    };

    let cfg = AnalysisConfig {
        max_states: 128,
        ..AnalysisConfig::default()
    };
    let ho_cfg = HigherOrderConfig::default();

    let disc = concrete.explore_lpn(&cfg);
    let ho_res = concrete.explore_higher_order(&cfg, ho_cfg);
    let _ = concrete.explore_timed_higher_order(
        &AnalysisConfig {
            max_states: 64,
            ..AnalysisConfig::default()
        },
        ho_cfg,
        NewlyEnabled::Atomic,
    );
    let _ = concrete.explore_timed_higher_order(
        &AnalysisConfig {
            max_states: 64,
            ..AnalysisConfig::default()
        },
        ho_cfg,
        NewlyEnabled::Intermediate,
    );

    // Differential & trait-object checks across BuiltinLpnBackend and BuiltinHigherOrderBackend.
    let lpn_backend = BuiltinLpnBackend::new(cfg);
    let ho_backend = BuiltinHigherOrderBackend::new(cfg, ho_cfg);
    let backends: [&dyn PnBackend; 2] = [&lpn_backend, &ho_backend];
    let dl_q = QuerySpec::DeadlockFreedom;
    let outside_q = QuerySpec::DeadlockFreedomOutside { allowed_places };
    let plain_lpn = !concrete.profiles.has_color_or_data()
        && !concrete.profiles.has_timing()
        && !concrete.profiles.has_priority();

    for q in [&dl_q, &outside_q] {
        let r_lpn = backends[0].verify(&concrete, q);
        let r_ho = backends[1].verify(&concrete, q);
        if plain_lpn
            && r_lpn.verdict != BackendVerdict::Unknown
            && r_ho.verdict != BackendVerdict::Unknown
        {
            assert_eq!(r_lpn.verdict, r_ho.verdict);
        }
    }

    // POR soundness check: explored states must be a subset of full discrete exploration.
    if let Some(m0) = concrete.initial_count_marking() {
        let ind = UnionIndependence(
            StructuralArcIndependence::from_net(&concrete.net, HashSet::new()),
            UnionIndependence(
                DataVarIndependence::from_model(&concrete, HashSet::new()),
                PriorityIndependence::from_model(&concrete),
            ),
        );
        let por_explorer = PorExplorer::new(
            cfg,
            PorPreservation::Safety,
            IndependenceAmpleSelector::new(ind),
        );
        let por = if concrete.profiles.has_priority() {
            por_explorer
                .explore(&concrete.net.with_priority(), m0)
                .expect("PorExplorer on PriorityView")
        } else {
            por_explorer
                .explore(&concrete.net, m0)
                .expect("PorExplorer on UniversalNet")
        };
        if !disc.truncated {
            let full_set: HashSet<_> = disc.states.iter().collect();
            for s in &por.states {
                assert!(full_set.contains(s));
            }
        }
    }

    // Structural semiflows & PInvariantProver soundness check against higher-order states.
    let limits = FarkasLimits { max_rows: 512 };
    let _ = p_semiflows(&concrete.net, limits);
    let _ = t_semiflows(&concrete.net, limits);
    let prover = PInvariantProver::new(limits);
    if let Ok(ho_graph) = ho_res {
        for &p in &places {
            if matches!(
                prover.prove(&concrete, &StructuralProperty::PlaceUnreachable { place: p }),
                StructuralVerdict::Proven { .. }
            ) {
                for s in &ho_graph.states {
                    assert_eq!(s.marking[p].total_count(), 0);
                }
            }
        }
        if places.len() >= 2 {
            let (p1, p2) = (places[0], places[1]);
            if matches!(
                prover.prove(&concrete, &StructuralProperty::MutualExclusion { p1, p2 }),
                StructuralVerdict::Proven { .. }
            ) {
                for s in &ho_graph.states {
                    assert!(
                        !(s.marking[p1].total_count() > 0 && s.marking[p2].total_count() > 0)
                    );
                }
            }
        }
    }

    // Composable profile-checked reduction pipeline.
    let mut pipe = ReductionPipeline::new();
    pipe.add_rule(Box::new(DuplicateSilentTransitionRule));
    let _ = concrete.reduce_model_with(&pipe, &PreservedSet::new());

    // Timed skeleton SCG exploration.
    let (timed, _deg) = concrete.to_timed_skeleton();
    if let Some(m0) = timed.initial_count_marking() {
        let _ = state_class_graph(
            &timed.net,
            m0,
            TpnSemantics::default(),
            &AnalysisConfig {
                max_states: 128,
                ..AnalysisConfig::default()
            },
        );
    }

    // Lossless unipn-model/3 JSON round-trip.
    if let Ok((json, _, exp_deg)) = JsonCodec.export(&concrete) {
        assert!(exp_deg.is_exact());
        let (round, _, imp_deg) = JsonCodec
            .import(&json)
            .expect("exported model must re-import");
        assert!(imp_deg.is_exact());
        assert_eq!(round, concrete);
    }
});
