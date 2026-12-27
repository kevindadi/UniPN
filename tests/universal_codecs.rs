use std::collections::BTreeMap;

use unipn::{
    ApproximationKind, ArcTiming, BackendResult, BackendTraceStep, BackendVerdict,
    BuiltinLpnBackend, CapacityPolicy, ClockPolicy, CodecError, ControlSub, DegradationReport,
    Distribution, ExternalCodec, IdMap, Interval, LolaCodec, OrisCodec, PlaceRoleTag, PnBackend,
    PnmlCodec, ProfileFlag, QuerySpec, RomeoCodec, TapaalCodec, TinaCodec, TimingSpec,
    UniversalBuilder, UniversalPlace, UpperBound,
};

#[test]
fn pnml_codec_round_trip_with_extended_arcs_and_degradation() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p 0", "a < b & \"c\"", 2);
    let p1 = builder.add_labeled_place("p1", "Out", 0);
    let p2 = builder.add_labeled_place("p2", "Guard", 1);
    let p3 = builder.add_labeled_place("p3", "Stop", 0);
    let t0 = builder.add_labeled_transition("t0", "step");
    builder.add_input(p0, t0, 2);
    builder.add_output(t0, p1, 3);
    builder.add_read(p2, t0, 1);
    builder.add_inhibitor(p3, t0, 1);
    builder.add_reset(p1, t0);

    let model = builder.build_model();
    let codec = PnmlCodec;
    let (xml, id_map, export_deg) = codec.export(&model).unwrap();
    assert!(export_deg.is_exact());
    assert_eq!(id_map.place_id(id_map.place_ext(p0).unwrap()), Some(p0));

    let (imported, import_map, import_deg) = codec.import(&xml).unwrap();
    assert!(import_deg.is_exact());
    assert_eq!(imported.net.num_places(), 4);
    assert_eq!(imported.net.num_transitions(), 1);
    assert_eq!(imported.initial.tokens(import_map.place_id(id_map.place_ext(p0).unwrap()).unwrap()), 2);
    assert_eq!(imported.net.place(p0).unwrap().kind.label, "a < b & \"c\"");
    assert_eq!(imported.net.arcs().len(), 5);
    assert!(imported.profiles.contains(ProfileFlag::ExtendedArcs));

    // Broadcast + Time must produce explicit degradations on PNML export.
    let mut lossy_b = UniversalBuilder::new();
    let lp0 = lossy_b.add_labeled_place("lp0", "LP0", 1);
    let lp1 = lossy_b.add_labeled_place("lp1", "LP1", 0);
    let lt0 = lossy_b.add_timed_transition("lt0", "lt", TimingSpec::interval(Interval::closed(1, 3)));
    lossy_b.add_broadcast(lp0, lt0, lp1);
    let (_, _, loss_deg) = codec.export(&lossy_b.build_model()).unwrap();
    assert_eq!(loss_deg.overall_kind(), ApproximationKind::Incomplete);
    assert!(loss_deg.entries.iter().any(|e| e.detail.contains("broadcast")));
    assert!(loss_deg.entries.iter().any(|e| e.dropped_profile == Some(ProfileFlag::Time)));
}

#[test]
fn tina_codec_round_trip_with_dense_intervals_and_extended_arcs() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "p0", 2);
    let p1 = builder.add_labeled_place("p1", "p1", 0);
    let p2 = builder.add_labeled_place("p2", "p2", 1);
    let p3 = builder.add_labeled_place("p3", "p3", 0);
    let t0 = builder.add_timed_transition("t0", "t0", TimingSpec::interval(Interval::closed(1, 5)));
    let t1 = builder.add_timed_transition("t1", "t1", TimingSpec::interval(Interval::left_open(0, 3)));
    let t2 = builder.add_timed_transition("t2", "t2", TimingSpec::interval(Interval::unbounded(2)));
    builder.add_input(p0, t0, 2);
    builder.add_read(p2, t0, 1);
    builder.add_inhibitor(p3, t0, 1);
    builder.add_output(t0, p1, 3);
    builder.add_input(p1, t1, 1);
    builder.add_output(t1, p0, 1);
    builder.add_input(p2, t2, 1);

    let codec = TinaCodec;
    let (text, _, export_deg) = codec.export(&builder.build_model()).unwrap();
    assert!(export_deg.is_exact());

    let (imported, _, import_deg) = codec.import(&text).unwrap();
    assert!(import_deg.is_exact());
    assert_eq!(imported.net.num_places(), 4);
    assert_eq!(imported.net.num_transitions(), 3);
    assert_eq!(
        imported.net.transition(t0).unwrap().kind.timing.as_ref().unwrap().interval,
        Interval::closed(1, 5)
    );
    assert_eq!(
        imported.net.transition(t1).unwrap().kind.timing.as_ref().unwrap().interval,
        Interval::left_open(0, 3)
    );
    assert_eq!(
        imported.net.transition(t2).unwrap().kind.timing.as_ref().unwrap().interval,
        Interval::unbounded(2)
    );
    assert_eq!(imported.net.arcs().len(), 7);

    // Stochastic + AgeMemory must produce explicit degradations on Tina export.
    let mut lossy_b = UniversalBuilder::new();
    let lp = lossy_b.add_labeled_place("p", "p", 1);
    let timing = TimingSpec::interval(Interval::closed(1, 2))
        .with_policy(ClockPolicy::AgeMemory)
        .with_distribution(Distribution::Deterministic { delay: 1.0 });
    let lt = lossy_b.add_timed_transition("t", "t", timing);
    lossy_b.add_input(lp, lt, 1);
    let (_, _, loss_deg) = codec.export(&lossy_b.build_model()).unwrap();
    assert!(loss_deg.entries.iter().any(|e| e.dropped_profile == Some(ProfileFlag::Stochastic)));
    assert!(loss_deg.entries.iter().any(|e| e.detail.contains("AgeMemory")));
}

#[test]
fn lola_codec_round_trip_and_extended_arc_degradation() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "p0", 3);
    let p1 = builder.add_labeled_place("p1", "p1", 0);
    let t0 = builder.add_labeled_transition("t0", "t0");
    builder.add_input(p0, t0, 2);
    builder.add_output(t0, p1, 4);

    let codec = LolaCodec;
    let (text, _, export_deg) = codec.export(&builder.build_model()).unwrap();
    assert!(export_deg.is_exact());

    let (imported, _, import_deg) = codec.import(&text).unwrap();
    assert!(import_deg.is_exact());
    assert_eq!(imported.initial.tokens(p0), 3);
    assert_eq!(imported.initial.tokens(p1), 0);
    assert_eq!(imported.net.input_weight(p0, t0), 2);
    assert_eq!(imported.net.output_weight(p1, t0), 4);

    let mut lossy_b = UniversalBuilder::new();
    let lp = lossy_b.add_labeled_place("p", "p", 1);
    let lt = lossy_b.add_timed_transition("t", "t", TimingSpec::interval(Interval::closed(0, 2)));
    lossy_b.add_inhibitor(lp, lt, 1);
    lossy_b.add_reset(lp, lt);
    let (_, _, loss_deg) = codec.export(&lossy_b.build_model()).unwrap();
    assert_eq!(loss_deg.overall_kind(), ApproximationKind::Incomplete);
    assert!(loss_deg.entries.iter().any(|e| e.detail.contains("read/inhibitor")));
    assert!(loss_deg.entries.iter().any(|e| e.detail.contains("reset")));
    assert!(loss_deg.entries.iter().any(|e| e.dropped_profile == Some(ProfileFlag::Time)));
}

#[test]
fn romeo_codec_round_trip_with_stopwatch_priority_and_infinity() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "Wait", 1);
    let p1 = builder.add_labeled_place("p1", "Done", 0);
    let p2 = builder.add_labeled_place("p2", "Flag", 0);
    let timing = TimingSpec::interval(Interval {
        lower: 1,
        lower_open: true,
        upper: UpperBound::Infinity,
    })
    .with_policy(ClockPolicy::AgeMemory);
    let t0 = builder.add_timed_transition("t0", "work", timing);
    builder.net_mut().transitions[t0.index()].kind.priority = 7;
    builder.add_input(p0, t0, 1);
    builder.add_read(p0, t0, 1);
    builder.add_inhibitor(p2, t0, 1);
    builder.add_reset(p2, t0);
    builder.add_output(t0, p1, 1);

    let codec = RomeoCodec;
    let (xml, _, export_deg) = codec.export(&builder.build_model()).unwrap();
    assert!(export_deg.is_exact());
    assert!(xml.contains("lft=\"infinti\""));
    assert!(xml.contains("stopwatch=\"true\""));

    let (imported, _, import_deg) = codec.import(&xml).unwrap();
    assert!(import_deg.is_exact());
    let it0 = &imported.net.transition(t0).unwrap().kind;
    assert_eq!(it0.priority, 7);
    assert_eq!(it0.timing.as_ref().unwrap().policy, ClockPolicy::AgeMemory);
    assert_eq!(
        it0.timing.as_ref().unwrap().interval,
        Interval {
            lower: 1,
            lower_open: true,
            upper: UpperBound::Infinity,
        }
    );
    assert_eq!(imported.net.arcs().len(), 5);
}

#[test]
fn tapaal_codec_round_trip_with_arc_age_intervals_and_urgency() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "Ready", 1);
    let p1 = builder.add_labeled_place("p1", "Done", 0);
    let p2 = builder.add_labeled_place("p2", "Block", 0);
    let t0 = builder.add_timed_transition(
        "t0",
        "fire",
        TimingSpec::interval(Interval::unbounded(0)).with_urgent(true),
    );
    builder.add_timed_input(p0, t0, 1, Interval::closed(1, 4));
    builder.add_output(t0, p1, 1);
    builder.add_inhibitor(p2, t0, 1);

    let codec = TapaalCodec;
    let (xml, _, export_deg) = codec.export(&builder.build_model()).unwrap();
    assert!(export_deg.is_exact());

    let (imported, _, import_deg) = codec.import(&xml).unwrap();
    assert!(import_deg.is_exact());
    assert!(imported.net.transition(t0).unwrap().kind.timing.as_ref().unwrap().urgent);
    assert!(
        imported
            .net
            .arcs()
            .iter()
            .any(|a| a.kind.timing == Some(ArcTiming::age(Interval::closed(1, 4))))
    );

    // Transition firing interval + stochastic must be explicitly degraded.
    let mut lossy_b = UniversalBuilder::new();
    let lp = lossy_b.add_labeled_place("lp", "LP", 1);
    let lt = lossy_b
        .add_stochastic_transition("lt", "lt", Distribution::Exponential { rate: 1.0 })
        .unwrap();
    lossy_b.add_input(lp, lt, 1);
    let (_, _, loss_deg) = codec.export(&lossy_b.build_model()).unwrap();
    assert!(loss_deg.entries.iter().any(|e| e.dropped_profile == Some(ProfileFlag::Stochastic)));
    assert!(loss_deg.entries.iter().any(|e| e.dropped_profile == Some(ProfileFlag::Time)));
}

#[test]
fn oris_codec_round_trip_preserves_all_seven_distributions_and_clock_policies() {
    let dists = [
        (
            Distribution::Immediate {
                weight: 2.5,
                priority: 4,
            },
            ClockPolicy::EnablingMemory,
        ),
        (
            Distribution::Deterministic { delay: 3.25 },
            ClockPolicy::AgeMemory,
        ),
        (
            Distribution::Exponential { rate: 0.75 },
            ClockPolicy::Resampling,
        ),
        (
            Distribution::Uniform { lo: 1.5, hi: 4.5 },
            ClockPolicy::EnablingMemory,
        ),
        (
            Distribution::Erlang {
                stages: 3,
                rate: 2.0,
            },
            ClockPolicy::AgeMemory,
        ),
        (
            Distribution::ExpPolynomial {
                support: Interval::left_open(1, 5),
                formula: "exp(-x) * (x < 3)".to_string(),
            },
            ClockPolicy::Resampling,
        ),
        (
            Distribution::General {
                support: Interval::right_open(2, 6),
                kind: "weibull".to_string(),
                params_json: "{\"k\":2,\"lambda\":1}".to_string(),
            },
            ClockPolicy::EnablingMemory,
        ),
    ];

    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "P0", 1);
    let p1 = builder.add_labeled_place("p1", "P1", 0);
    for (i, (dist, policy)) in dists.iter().enumerate() {
        let (mut timing, _) = TimingSpec::from_distribution(dist.clone()).unwrap();
        timing.policy = *policy;
        let tid = builder.add_timed_transition(format!("t{i}"), format!("t{i}"), timing);
        builder.add_input(p0, tid, 1);
        builder.add_output(tid, p1, 1);
    }

    let codec = OrisCodec;
    let (xml, _, export_deg) = codec.export(&builder.build_model()).unwrap();
    assert!(export_deg.is_exact());

    let (imported, _, import_deg) = codec.import(&xml).unwrap();
    assert!(import_deg.is_exact());
    for (i, (dist, policy)) in dists.iter().enumerate() {
        let ts = imported.net.transitions[i].kind.timing.as_ref().unwrap();
        assert_eq!(ts.policy, *policy);
        assert_eq!(ts.distribution.as_ref(), Some(dist));
    }
}

#[test]
fn builtin_lpn_backend_verifies_exact_and_guards_over_approx_soundness() {
    let backend = BuiltinLpnBackend::default();

    // 1. Exact LPN with a reachable deadlock.
    let mut b_dead = UniversalBuilder::new();
    let start = b_dead.add_marked_place(
        "start",
        UniversalPlace::labeled("BB").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let full = b_dead.add_bounded_place("full", "Full", 1, 1, CapacityPolicy::Reject);
    let t_dead = b_dead.add_labeled_transition("t_dead", "enter");
    b_dead.add_input(start, t_dead, 1);
    b_dead.add_output(t_dead, full, 1);
    let dead_res = backend.verify(&b_dead.build_model(), &QuerySpec::DeadlockFreedom);
    assert_eq!(dead_res.verdict, BackendVerdict::Violated);

    // 2. Exact LPN terminating cleanly on FunctionEnd.
    let mut b_ok = UniversalBuilder::new();
    let s = b_ok.add_marked_place(
        "s",
        UniversalPlace::labeled("Start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let e = b_ok.add_marked_place(
        "e",
        UniversalPlace::labeled("End").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t_ok = b_ok.add_labeled_transition("t_ok", "finish");
    b_ok.add_input(s, t_ok, 1);
    b_ok.add_output(t_ok, e, 1);
    let ok_model = b_ok.build_model();
    assert_eq!(
        backend.verify(&ok_model, &QuerySpec::DeadlockFreedom).verdict,
        BackendVerdict::Satisfied
    );
    let reach_ok = backend.verify(
        &ok_model,
        &QuerySpec::ReachableMarking {
            required_tokens: BTreeMap::from([(e, 1)]),
        },
    );
    assert_eq!(reach_ok.verdict, BackendVerdict::Satisfied);
    assert_eq!(reach_ok.witness.len(), 1);
    assert_eq!(reach_ok.witness[0].transition, Some(t_ok));

    // 3. Non-LPN (timed) model triggers OverApprox soundness guards.
    let mut b_timed = UniversalBuilder::new();
    let tp0 = b_timed.add_labeled_place("tp0", "TP0", 1);
    let tp1 = b_timed.add_labeled_place("tp1", "TP1", 0);
    let tt0 = b_timed.add_timed_transition(
        "tt0",
        "step",
        TimingSpec::interval(Interval::closed(1, 3)),
    );
    b_timed.add_input(tp0, tt0, 1);
    b_timed.add_output(tt0, tp1, 1);
    let timed_model = b_timed.build_model();

    assert_eq!(
        backend.verify(&timed_model, &QuerySpec::DeadlockFreedom).verdict,
        BackendVerdict::Unknown
    );
    assert_eq!(
        backend
            .verify(
                &timed_model,
                &QuerySpec::ReachableMarking {
                    required_tokens: BTreeMap::from([(tp1, 1)]),
                },
            )
            .verdict,
        BackendVerdict::Unknown
    );
    assert_eq!(
        backend
            .verify(
                &timed_model,
                &QuerySpec::ReachableMarking {
                    required_tokens: BTreeMap::from([(tp1, 2)]),
                },
            )
            .verdict,
        BackendVerdict::Violated
    );
    let bound = backend.verify(&timed_model, &QuerySpec::PlaceBound { place: tp1 });
    assert_eq!(bound.verdict, BackendVerdict::Satisfied);
    assert!(bound.summary.contains("max_tokens=1"));
    assert!(bound.summary.contains("sound upper bound"));

    assert_eq!(
        backend
            .verify(
                &timed_model,
                &QuerySpec::Ctl {
                    formula: "AG true".to_string(),
                },
            )
            .verdict,
        BackendVerdict::Unsupported
    );

    // Witness ID resolution via IdMap.
    let mut id_map = IdMap::new();
    id_map.insert_transition(tt0, "ext_t0");
    let mut ext_res = BackendResult {
        backend: "external".to_string(),
        verdict: BackendVerdict::Violated,
        witness: vec![BackendTraceStep {
            transition: None,
            external_id: "ext_t0".to_string(),
            delay: Some("1.5".to_string()),
        }],
        degradations: DegradationReport::new(),
        summary: "sample".to_string(),
    };
    ext_res.resolve_witness_ids(&id_map);
    assert_eq!(ext_res.witness[0].transition, Some(tt0));
}

#[test]
fn malformed_inputs_return_codec_parse_errors_without_panicking() {
    let cases: Vec<(Box<dyn ExternalCodec>, &str)> = vec![
        (Box::new(PnmlCodec), "<pnml><net><place id=\"p0\"></pnml>"),
        (Box::new(PnmlCodec), "<wrong/>"),
        (Box::new(TinaCodec), "tr t0 p0 -> p1"),
        (Box::new(TinaCodec), "garbage directive"),
        (Box::new(LolaCodec), "PLACE p0; TRANSITION t0 p0: 1;"),
        (Box::new(LolaCodec), "{ unterminated comment"),
        (Box::new(RomeoCodec), "<TPN><transition id=\"1\" eft=\"5\" lft=\"2\"/></TPN>"),
        (Box::new(TapaalCodec), "<pnml><net><inputArc source=\"missing\" target=\"t\"/></net></pnml>"),
        (Box::new(OrisCodec), "<tpn><transition id=\"t0\"><distribution type=\"EXP\" rate=\"-1\"/></transition></tpn>"),
        (Box::new(OrisCodec), ""),
    ];

    for (codec, input) in cases {
        let err = codec.import(input).unwrap_err();
        assert!(
            matches!(err, CodecError::ParseError { .. }),
            "expected ParseError for {}, got {err:?}",
            codec.format_id()
        );
    }
}
