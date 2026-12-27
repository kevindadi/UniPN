#![allow(dead_code)]

use proptest::prelude::*;
use unipn::{
    ArcDataSpec, ArcDir, ArcTiming, BoolExpr, CapacityPolicy, ClockPolicy, CmpOp, ColorSort,
    ConcreteVal, ControlSub, DataStoreSpec, DataVal, Distribution, Expr, Interval, Op,
    PlaceRoleTag, TimingSpec, TokenBag, TokenInit, TransitionDataSpec, UniversalArc,
    UniversalBuilder, UniversalModel, UniversalPlace, UniversalTransition, UpperBound, Val,
    VarUpdate,
};

pub fn arb_interval() -> impl Strategy<Value = Interval> {
    prop_oneof![
        (0u64..=6, 0u64..=6).prop_map(|(a, b)| {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            Interval::closed(lo, hi)
        }),
        (0u64..=5, 1u64..=6).prop_map(|(a, b)| {
            let (lo, hi) = if a < b { (a, b) } else { (b - 1, b) };
            Interval::open(lo, hi)
        }),
        (0u64..=5, 1u64..=6).prop_map(|(a, b)| {
            let (lo, hi) = if a < b { (a, b) } else { (b - 1, b) };
            Interval::left_open(lo, hi)
        }),
        (0u64..=5, 1u64..=6).prop_map(|(a, b)| {
            let (lo, hi) = if a < b { (a, b) } else { (b - 1, b) };
            Interval::right_open(lo, hi)
        }),
        (0u64..=6).prop_map(Interval::unbounded),
    ]
}

pub fn arb_finite_distribution() -> impl Strategy<Value = Distribution> {
    prop_oneof![
        ((1u32..=20), -3i32..=3).prop_map(|(w, priority)| Distribution::Immediate {
            weight: w as f64 / 4.0,
            priority,
        }),
        (0u32..=24).prop_map(|d| Distribution::Deterministic {
            delay: d as f64 / 4.0,
        }),
        (1u32..=20).prop_map(|r| Distribution::Exponential {
            rate: r as f64 / 4.0,
        }),
        (0u32..=12, 0u32..=12).prop_map(|(a, b)| {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            Distribution::Uniform {
                lo: lo as f64 / 4.0,
                hi: hi as f64 / 4.0,
            }
        }),
        (1u32..=4, 1u32..=16).prop_map(|(stages, r)| Distribution::Erlang {
            stages,
            rate: r as f64 / 4.0,
        }),
        (arb_interval(), "[a-z0-9 +*-]{1,12}")
            .prop_map(|(support, formula)| Distribution::ExpPolynomial { support, formula }),
        (arb_interval(), "[a-z]{1,8}", "[a-z0-9:{}\" ]{0,16}").prop_map(
            |(support, kind, params_json)| Distribution::General {
                support,
                kind,
                params_json,
            }
        ),
    ]
}

pub fn arb_clock_policy() -> impl Strategy<Value = ClockPolicy> {
    prop_oneof![
        Just(ClockPolicy::EnablingMemory),
        Just(ClockPolicy::AgeMemory),
        Just(ClockPolicy::Resampling),
    ]
}

pub fn arb_color_sort() -> impl Strategy<Value = ColorSort> {
    prop_oneof![
        Just(ColorSort::Dot),
        Just(ColorSort::Bool),
        prop::option::of((-4i64..=4, -4i64..=4).prop_map(|(a, b)| if a <= b {
            (a, b)
        } else {
            (b, a)
        }))
        .prop_map(|domain| ColorSort::Int { domain }),
        Just(ColorSort::String),
        prop::collection::vec("[a-z]{1,4}", 1..=3).prop_map(ColorSort::Enum),
        "[A-Z][a-z]{1,6}".prop_map(ColorSort::Named),
    ]
}

pub fn arb_var_name() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("x".to_string()),
        Just("y".to_string()),
        Just("z".to_string()),
    ]
}

pub fn arb_concrete_val() -> impl Strategy<Value = ConcreteVal> {
    prop_oneof![
        any::<bool>().prop_map(ConcreteVal::Bool),
        prop_oneof![
            -5i64..=5,
            Just(0),
            Just(-1),
            Just(i64::MIN),
            Just(i64::MAX),
        ]
        .prop_map(ConcreteVal::Int),
        "[a-z]{0,4}".prop_map(ConcreteVal::Str),
        "[A-Z]{1,3}".prop_map(ConcreteVal::Enum),
    ]
}

pub fn arb_val() -> impl Strategy<Value = Val> {
    prop_oneof![
        arb_concrete_val().prop_map(Val::Concrete),
        Just(Val::Unknown),
    ]
}

pub fn arb_data_val() -> impl Strategy<Value = DataVal> {
    let leaf = prop_oneof![
        any::<bool>().prop_map(DataVal::Bool),
        (-5i64..=5).prop_map(DataVal::Int),
        "[a-z]{0,4}".prop_map(DataVal::Str),
        "[A-Z]{1,3}".prop_map(DataVal::Enum),
        Just(DataVal::Unknown),
    ];
    leaf.prop_recursive(2, 6, 3, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..=3).prop_map(DataVal::Array),
            prop::collection::btree_map("[a-z]{1,3}", inner, 0..=2).prop_map(DataVal::Struct),
        ]
    })
}

pub fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::Add),
        Just(Op::Sub),
        Just(Op::Mul),
        Just(Op::Div),
        Just(Op::Mod),
    ]
}

pub fn arb_cmp_op() -> impl Strategy<Value = CmpOp> {
    prop_oneof![
        Just(CmpOp::Eq),
        Just(CmpOp::Ne),
        Just(CmpOp::Lt),
        Just(CmpOp::Le),
        Just(CmpOp::Gt),
        Just(CmpOp::Ge),
    ]
}

pub fn arb_expr() -> impl Strategy<Value = Expr> {
    let leaf = prop_oneof![
        arb_val().prop_map(Expr::Lit),
        arb_var_name().prop_map(Expr::Ref),
    ];
    leaf.prop_recursive(3, 8, 2, |inner| {
        (arb_op(), inner.clone(), inner).prop_map(|(op, lhs, rhs)| Expr::BinOp {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        })
    })
}

pub fn arb_bool_expr() -> impl Strategy<Value = BoolExpr> {
    let leaf = prop_oneof![
        Just(BoolExpr::True),
        (arb_cmp_op(), arb_expr(), arb_expr()).prop_map(|(op, lhs, rhs)| BoolExpr::Cmp {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        }),
    ];
    leaf.prop_recursive(3, 8, 2, |inner| {
        prop_oneof![
            (inner.clone(), inner.clone())
                .prop_map(|(a, b)| BoolExpr::And(Box::new(a), Box::new(b))),
            (inner.clone(), inner.clone())
                .prop_map(|(a, b)| BoolExpr::Or(Box::new(a), Box::new(b))),
            inner.prop_map(|a| BoolExpr::Not(Box::new(a))),
        ]
    })
}

#[derive(Clone, Debug)]
struct RawArc {
    place_idx: usize,
    tr_idx: usize,
    dir_tag: u8,
    bcast_to: usize,
    weight: usize,
}

fn arb_arc_list(
    n_places: usize,
    n_transitions: usize,
    allow_broadcast: bool,
    allow_reset: bool,
) -> impl Strategy<Value = Vec<RawArc>> {
    let max_dir = if allow_broadcast {
        5u8
    } else if allow_reset {
        4u8
    } else {
        3u8
    };
    prop::collection::vec(
        (0..n_places, 0..n_transitions, 0..=max_dir, 0..n_places, 1usize..=2),
        0..=(n_places + n_transitions + 3),
    )
    .prop_map(|items| {
        let mut seen_bcast = std::collections::BTreeSet::new();
        items
            .into_iter()
            .filter_map(|(place_idx, tr_idx, dir_tag, bcast_to, weight)| {
                if dir_tag >= 5 && !seen_bcast.insert((tr_idx, place_idx)) {
                    return None;
                }
                Some(RawArc {
                    place_idx,
                    tr_idx,
                    dir_tag,
                    bcast_to,
                    weight,
                })
            })
            .collect()
    })
}

fn apply_raw_arc(b: &mut UniversalBuilder, places: &[unipn::PlaceId], trs: &[unipn::TransitionId], raw: &RawArc, arc_kind: UniversalArc) {
    let p = places[raw.place_idx];
    let t = trs[raw.tr_idx];
    let dir = match raw.dir_tag {
        0 => ArcDir::Input,
        1 => ArcDir::Output,
        2 => ArcDir::Read,
        3 => ArcDir::Inhibitor,
        4 => ArcDir::Reset,
        _ => ArcDir::Broadcast {
            to: places[raw.bcast_to],
        },
    };
    let w = if matches!(dir, ArcDir::Reset | ArcDir::Broadcast { .. }) {
        1
    } else {
        raw.weight
    };
    b.add_arc(p, t, dir, w, arc_kind);
}

pub fn arb_discrete_lpn_model() -> impl Strategy<Value = UniversalModel> {
    (2usize..=5, 1usize..=4)
        .prop_flat_map(|(np, nt)| {
            let places = prop::collection::vec(
                (0usize..=3, prop::option::of(1usize..=3), any::<bool>(), 0u8..=3),
                np,
            );
            let trs = prop::collection::vec(-2i32..=2, nt);
            let arcs = arb_arc_list(np, nt, true, true);
            (Just(np), Just(nt), places, trs, arcs)
        })
        .prop_map(|(_, _, places_spec, trs_spec, arcs_spec)| {
            let mut b = UniversalBuilder::new();
            let mut places = Vec::with_capacity(places_spec.len());
            for (i, (tokens, cap, clamp, role_tag)) in places_spec.into_iter().enumerate() {
                let role = match role_tag {
                    0 => PlaceRoleTag::Generic,
                    1 => PlaceRoleTag::Control(ControlSub::BasicBlock),
                    2 => PlaceRoleTag::Control(ControlSub::FunctionEnd),
                    _ => PlaceRoleTag::Resource,
                };
                let policy = if clamp {
                    CapacityPolicy::Clamp
                } else {
                    CapacityPolicy::Reject
                };
                let kind = UniversalPlace::labeled(format!("P{i}"))
                    .with_role(role)
                    .with_capacity(cap, policy);
                places.push(b.add_marked_place(format!("p{i}"), kind, tokens));
            }
            let mut trs = Vec::with_capacity(trs_spec.len());
            for (i, prio) in trs_spec.into_iter().enumerate() {
                let kind = UniversalTransition::labeled(format!("T{i}")).with_priority(prio);
                trs.push(b.add_transition(format!("t{i}"), kind));
            }
            for raw in &arcs_spec {
                apply_raw_arc(&mut b, &places, &trs, raw, UniversalArc::default());
            }
            b.build_model()
        })
}

pub fn arb_timed_skeleton_model() -> impl Strategy<Value = UniversalModel> {
    (2usize..=4, 1usize..=3)
        .prop_flat_map(|(np, nt)| {
            let tokens = prop::collection::vec(0usize..=2, np);
            let arcs = arb_arc_list(np, nt, false, true);
            (Just(np), Just(nt), tokens, arcs)
        })
        .prop_map(|(_, nt, tokens, arcs_spec)| {
            let mut b = UniversalBuilder::new();
            let mut places = Vec::with_capacity(tokens.len());
            for (i, tok) in tokens.into_iter().enumerate() {
                places.push(b.add_marked_place(
                    format!("p{i}"),
                    UniversalPlace::labeled(format!("P{i}")),
                    tok,
                ));
            }
            let mut trs = Vec::with_capacity(nt);
            for i in 0..nt {
                let timing = TimingSpec::interval(Interval {
                    lower: 0,
                    lower_open: false,
                    upper: UpperBound::Infinity,
                });
                trs.push(b.add_timed_transition(format!("t{i}"), format!("T{i}"), timing));
            }
            for raw in &arcs_spec {
                apply_raw_arc(&mut b, &places, &trs, raw, UniversalArc::default());
            }
            b.build_model()
        })
}

pub fn arb_full_universal_model() -> impl Strategy<Value = UniversalModel> {
    arb_discrete_lpn_model().prop_flat_map(|base| {
        let np = base.net.num_places();
        let nt = base.net.num_transitions();
        let na = base.net.arcs().len();
        let sorts = prop::collection::vec(prop::option::of(arb_color_sort()), np);
        let timings = prop::collection::vec(
            prop::option::of((
                arb_interval(),
                arb_clock_policy(),
                prop::option::of(-1i32..=2),
                any::<bool>(),
                prop::option::of(arb_finite_distribution()),
            )),
            nt,
        );
        let t_data = prop::collection::vec(
            prop::option::of((
                prop::option::of(arb_bool_expr()),
                prop::option::of(arb_var_name().prop_flat_map(|k| arb_expr().prop_map(move |e| (k.clone(), e)))),
            )),
            nt,
        );
        let a_timing = prop::collection::vec(prop::option::of(arb_interval()), na);
        let a_expr = prop::collection::vec(prop::option::of("[a-z0-9`]{1,6}"), na);
        let init_vars = prop::collection::btree_map(arb_var_name(), arb_data_val(), 0..=2);
        let init_toks = prop::collection::vec(prop::collection::vec(arb_data_val(), 0..=2), np);
        (Just(base), sorts, timings, t_data, a_timing, a_expr, init_vars, init_toks).prop_map(
            |(mut model, sorts, timings, t_data, a_timing, a_expr, init_vars, init_toks)| {
                let (mut places, mut trs, mut arcs) = model.net.into_parts();
                for (p, sort) in places.iter_mut().zip(sorts) {
                    p.kind.color_sort = sort;
                }
                for ((t, timing_opt), data_opt) in trs.iter_mut().zip(timings).zip(t_data) {
                    if let Some((iv, policy, core, urgent, dist)) = timing_opt {
                        let mut ts = TimingSpec::interval(iv)
                            .with_policy(policy)
                            .with_core(core)
                            .with_urgent(urgent);
                        if let Some(d) = dist {
                            ts = ts.with_distribution(d);
                        }
                        t.kind.timing = Some(ts);
                    }
                    if let Some((g_opt, upd_opt)) = data_opt {
                        let mut spec = TransitionDataSpec {
                            guard: g_opt,
                            ..Default::default()
                        };
                        if let Some((k, e)) = upd_opt {
                            let mut map = VarUpdate::new();
                            map.insert(k, e);
                            spec.update = Some(map);
                        }
                        if !spec.is_empty() {
                            t.kind.data = Some(spec);
                        }
                    }
                }
                for ((arc, age_opt), expr_opt) in arcs.iter_mut().zip(a_timing).zip(a_expr) {
                    if let Some(iv) = age_opt {
                        arc.kind.timing = Some(ArcTiming::age(iv));
                    }
                    if let Some(expr) = expr_opt {
                        arc.kind.data = Some(ArcDataSpec::arc_expr(expr));
                    }
                }
                model.net = unipn::UniversalNet::from_parts(places, trs, arcs);
                let mut store = DataStoreSpec::new();
                store.init_vars = init_vars;
                store.domains.insert("x".into(), (-4, 4));
                for (idx, toks) in init_toks.into_iter().enumerate() {
                    if !toks.is_empty() {
                        model.initial.0[idx] = TokenInit::Bag(TokenBag::from_tokens(toks));
                    }
                }
                let model = model.with_data_store(store);
                let inferred = UniversalModel::infer_profile_with_store(
                    &model.net,
                    &model.initial,
                    &model.data_store,
                    &model.param_spec,
                );
                UniversalModel::with_profiles(model.net, model.initial, inferred)
                    .with_data_store(model.data_store)
            },
        )
    })
}
