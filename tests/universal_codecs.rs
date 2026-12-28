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

    // 3. Explicit BasicBlock sink is a deadlock, while FunctionEnd and Generic sinks remain terminal.
    let mut b_sink = UniversalBuilder::new();
    let s_bb = b_sink.add_marked_place(
        "s_bb",
        UniversalPlace::labeled("Start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let wait_sink = b_sink.add_marked_place(
        "wait_sink",
        UniversalPlace::labeled("Wait").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        0,
    );
    let t_enter = b_sink.add_labeled_transition("t_enter", "wait");
    b_sink.add_input(s_bb, t_enter, 1);
    b_sink.add_output(t_enter, wait_sink, 1);
    let sink_model = b_sink.build_model();
    assert_eq!(
        backend.verify(&sink_model, &QuerySpec::DeadlockFreedom).verdict,
        BackendVerdict::Violated
    );

    let mut b_gen = UniversalBuilder::new();
    let p_gen = b_gen.add_marked_place(
        "p_gen",
        UniversalPlace::labeled("GenericSink").with_role(PlaceRoleTag::Generic),
        1,
    );
    let _ = p_gen;
    assert_eq!(
        backend
            .verify(&b_gen.build_model(), &QuerySpec::DeadlockFreedom)
            .verdict,
        BackendVerdict::Satisfied
    );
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

#[test]
fn duplicate_ids_and_cross_collisions_are_rejected_across_codecs() {
    let cases: Vec<(Box<dyn ExternalCodec>, &str)> = vec![
        (
            Box::new(PnmlCodec),
            "<pnml><net><place id=\"p0\"/><place id=\"p0\"/></net></pnml>",
        ),
        (
            Box::new(PnmlCodec),
            "<pnml><net><transition id=\"t0\"/><transition id=\"t0\"/></net></pnml>",
        ),
        (
            Box::new(PnmlCodec),
            "<pnml><net><place id=\"x\"/><transition id=\"x\"/></net></pnml>",
        ),
        (
            Box::new(TinaCodec),
            "pl p0\npl p0\n",
        ),
        (
            Box::new(TinaCodec),
            "pl p0\ntr t0 p0 -> p0\ntr t0 p0 -> p0\n",
        ),
        (
            Box::new(LolaCodec),
            "PLACE p0, p0;",
        ),
        (
            Box::new(LolaCodec),
            "PLACE p0; TRANSITION t0 CONSUME p0: 1; PRODUCE p0: 1; TRANSITION t0 CONSUME p0: 1; PRODUCE p0: 1;",
        ),
        (
            Box::new(RomeoCodec),
            "<TPN><place id=\"1\"/><place id=\"1\"/></TPN>",
        ),
        (
            Box::new(RomeoCodec),
            "<TPN><transition id=\"1\"/><transition id=\"1\"/></TPN>",
        ),
        (
            Box::new(TapaalCodec),
            "<pnml><net><place id=\"p0\"/><place id=\"p0\"/></net></pnml>",
        ),
        (
            Box::new(TapaalCodec),
            "<pnml><net><transition id=\"t0\"/><transition id=\"t0\"/></net></pnml>",
        ),
        (
            Box::new(OrisCodec),
            "<tpn><place id=\"p0\"/><place id=\"p0\"/></tpn>",
        ),
        (
            Box::new(OrisCodec),
            "<tpn><transition id=\"t0\"/><transition id=\"t0\"/></tpn>",
        ),
    ];

    for (codec, input) in cases {
        let err = codec.import(input).unwrap_err();
        assert!(
            matches!(err, CodecError::ParseError { .. }),
            "expected ParseError for duplicate id in {}, got {err:?}",
            codec.format_id()
        );
    }

    // Romeo uses independent numeric ID spaces for places and transitions.
    let (romeo_ok, _, _) = RomeoCodec
        .import("<TPN><place id=\"1\"/><transition id=\"1\"/><arc place=\"1\" transition=\"1\" type=\"PlaceTransition\" weight=\"1\"/></TPN>")
        .unwrap();
    assert_eq!(romeo_ok.net.num_places(), 1);
    assert_eq!(romeo_ok.net.num_transitions(), 1);
}

#[test]
fn zero_weight_arcs_are_rejected_while_zero_markings_remain_valid() {
    let cases: Vec<(Box<dyn ExternalCodec>, &str)> = vec![
        (
            Box::new(PnmlCodec),
            "<pnml><net><place id=\"p0\"/><transition id=\"t0\"/><arc id=\"a0\" source=\"p0\" target=\"t0\"><inscription><text>0</text></inscription></arc></net></pnml>",
        ),
        (
            Box::new(PnmlCodec),
            "<pnml><net><place id=\"p0\"/><transition id=\"t0\"/><arc id=\"a0\" source=\"p0\" target=\"t0\"><inscription><text>0</text></inscription><type value=\"read\"/></arc></net></pnml>",
        ),
        (
            Box::new(PnmlCodec),
            "<pnml><net><place id=\"p0\"/><transition id=\"t0\"/><arc id=\"a0\" source=\"p0\" target=\"t0\"><inscription><text>0</text></inscription><type value=\"inhibitor\"/></arc></net></pnml>",
        ),
        (Box::new(TinaCodec), "pl p0\ntr t0 p0*0 -> p0\n"),
        (Box::new(TinaCodec), "pl p0\ntr t0 p0 -> p0*0\n"),
        (
            Box::new(LolaCodec),
            "PLACE p0; TRANSITION t0 CONSUME p0: 0; PRODUCE p0: 1;",
        ),
        (
            Box::new(LolaCodec),
            "PLACE p0; TRANSITION t0 CONSUME p0: 1; PRODUCE p0: 0;",
        ),
        (
            Box::new(RomeoCodec),
            "<TPN><place id=\"1\"/><transition id=\"1\"/><arc place=\"1\" transition=\"1\" type=\"PlaceTransition\" weight=\"0\"/></TPN>",
        ),
        (
            Box::new(TapaalCodec),
            "<pnml><net><place id=\"p0\"/><transition id=\"t0\"/><inputArc source=\"p0\" target=\"t0\" weight=\"0\"/></net></pnml>",
        ),
        (
            Box::new(TapaalCodec),
            "<pnml><net><place id=\"p0\"/><transition id=\"t0\"/><outputArc source=\"t0\" target=\"p0\" weight=\"0\"/></net></pnml>",
        ),
        (
            Box::new(TapaalCodec),
            "<pnml><net><place id=\"p0\"/><transition id=\"t0\"/><inhibitorArc source=\"p0\" target=\"t0\" weight=\"0\"/></net></pnml>",
        ),
        (
            Box::new(OrisCodec),
            "<tpn><place id=\"p0\"/><transition id=\"t0\"/><arc place=\"p0\" transition=\"t0\" kind=\"input\" weight=\"0\"/></tpn>",
        ),
    ];

    for (codec, input) in cases {
        let err = codec.import(input).unwrap_err();
        assert!(
            matches!(err, CodecError::ParseError { .. }),
            "expected ParseError for zero-weight arc in {}, got {err:?}",
            codec.format_id()
        );
    }

    // Zero initial markings and reset arcs remain valid.
    let (lola, _, _) = LolaCodec
        .import("PLACE p0; MARKING p0: 0; TRANSITION t0 CONSUME p0: 1; PRODUCE p0: 1;")
        .unwrap();
    assert_eq!(lola.initial.tokens(unipn::PlaceId(0)), 0);

    let (pnml, _, _) = PnmlCodec
        .import("<pnml><net><place id=\"p0\"><initialMarking><text>0</text></initialMarking></place><transition id=\"t0\"/><arc id=\"a0\" source=\"p0\" target=\"t0\"><inscription><text>0</text></inscription><type value=\"reset\"/></arc></net></pnml>")
        .unwrap();
    assert_eq!(pnml.net.arcs().len(), 1);
}

#[test]
fn tapaal_mixed_urgent_and_non_urgent_unbounded_export_is_exact() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "P0", 1);
    let p1 = builder.add_labeled_place("p1", "P1", 0);
    let t_urgent = builder.add_timed_transition(
        "t_urgent",
        "urgent",
        TimingSpec::interval(Interval::unbounded(0)).with_urgent(true),
    );
    let t_plain = builder.add_timed_transition(
        "t_plain",
        "plain",
        TimingSpec::interval(Interval::unbounded(0)).with_urgent(false),
    );
    builder.add_input(p0, t_urgent, 1);
    builder.add_output(t_urgent, p1, 1);
    builder.add_input(p1, t_plain, 1);
    builder.add_output(t_plain, p0, 1);
    let model = builder.build_model();

    let (_, _, tapaal_deg) = TapaalCodec.export(&model).unwrap();
    assert!(
        tapaal_deg.is_exact(),
        "expected exact TAPAAL export, got {tapaal_deg:?}"
    );

    let (_, _, pnml_deg) = PnmlCodec.export(&model).unwrap();
    assert!(
        pnml_deg
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Time) && e.detail.contains("urgency"))
    );
    assert!(
        !pnml_deg
            .entries
            .iter()
            .any(|e| e.detail.contains("transition timing intervals dropped")),
        "unexpected spurious interval-drop entry: {pnml_deg:?}"
    );
}

#[test]
fn lola_keyword_boundaries_and_tina_tab_separators_parse_cleanly() {
    let err = LolaCodec.import("PLACEHOLDER p0;").unwrap_err();
    assert!(matches!(err, CodecError::ParseError { .. }));

    let (lola, lola_map, _) = LolaCodec
        .import("PLACE p0, p1; TRANSITION t_CONSUME CONSUME p0: 1; PRODUCE p1: 1;")
        .unwrap();
    assert_eq!(lola.net.num_places(), 2);
    assert!(lola_map.transition_id("t_CONSUME").is_some());

    let (tina, tina_map, _) = TinaCodec.import("pl\tp0 (1)\npl\tp1\ntr\tt0 [0,1] p0 -> p1\n").unwrap();
    assert_eq!(tina.net.num_places(), 2);
    assert_eq!(tina.net.num_transitions(), 1);
    assert_eq!(tina.initial.tokens(tina_map.place_id("p0").unwrap()), 1);
}

#[test]
fn xml_doctype_declarations_are_skipped_and_unterminated_rejected() {
    let doc = concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE pnml [ <!ELEMENT pnml ANY> <!-- ] --> ]>\n",
        "<pnml><net><place id=\"p0\"/></net></pnml>",
    );
    let (model, _, _) = PnmlCodec.import(doc).unwrap();
    assert_eq!(model.net.num_places(), 1);

    let err = PnmlCodec
        .import("<!DOCTYPE pnml [ <!ELEMENT pnml ANY> <pnml/>")
        .unwrap_err();
    assert!(matches!(err, CodecError::ParseError { .. }));
}

#[test]
fn invalid_timing_and_distributions_fail_export_with_invalid_model() {
    let bad_interval = Interval {
        lower: 5,
        lower_open: false,
        upper: UpperBound::Finite {
            value: 2,
            open: false,
        },
    };

    let mut b_bad_dist = UniversalBuilder::new();
    let p = b_bad_dist.add_labeled_place("p", "p", 1);
    let t = b_bad_dist.add_timed_transition(
        "t",
        "t",
        TimingSpec::interval(Interval::closed(0, 1))
            .with_distribution(Distribution::Exponential { rate: -1.0 }),
    );
    b_bad_dist.add_input(p, t, 1);
    assert!(matches!(
        OrisCodec.export(&b_bad_dist.build_model()),
        Err(CodecError::InvalidModel { .. })
    ));

    let mut b_bad_iv = UniversalBuilder::new();
    let p2 = b_bad_iv.add_labeled_place("p2", "p2", 1);
    let t2 = b_bad_iv.add_timed_transition("t2", "t2", TimingSpec::interval(bad_interval));
    b_bad_iv.add_input(p2, t2, 1);
    let bad_iv_model = b_bad_iv.build_model();
    assert!(matches!(
        TinaCodec.export(&bad_iv_model),
        Err(CodecError::InvalidModel { .. })
    ));
    assert!(matches!(
        RomeoCodec.export(&bad_iv_model),
        Err(CodecError::InvalidModel { .. })
    ));

    let mut b_bad_arc = UniversalBuilder::new();
    let p3 = b_bad_arc.add_labeled_place("p3", "p3", 1);
    let t3 = b_bad_arc.add_labeled_transition("t3", "t3");
    b_bad_arc.add_timed_input(p3, t3, 1, bad_interval);
    assert!(matches!(
        TapaalCodec.export(&b_bad_arc.build_model()),
        Err(CodecError::InvalidModel { .. })
    ));
}

#[test]
fn oris_import_preserves_immediate_priority_in_both_directions() {
    let xml_dist_prio = r#"<tpn>
      <place id="p0" marking="1"/>
      <transition id="t0">
        <distribution type="IMM" weight="2.5" priority="4"/>
      </transition>
      <arc place="p0" transition="t0" kind="input" weight="1"/>
    </tpn>"#;
    let (m1, _, _) = OrisCodec.import(xml_dist_prio).unwrap();
    let t0 = &m1.net.transitions[0].kind;
    assert_eq!(t0.priority, 4);
    assert!(m1.profiles.contains(ProfileFlag::Priority));

    let xml_tr_prio = r#"<tpn>
      <place id="p0" marking="1"/>
      <transition id="t0" priority="4">
        <distribution type="IMM" weight="2.5"/>
      </transition>
      <arc place="p0" transition="t0" kind="input" weight="1"/>
    </tpn>"#;
    let (m2, _, _) = OrisCodec.import(xml_tr_prio).unwrap();
    assert_eq!(m2.net.transitions[0].kind.priority, 4);
    assert_eq!(
        m2.net.transitions[0]
            .kind
            .timing
            .as_ref()
            .unwrap()
            .distribution,
        Some(Distribution::Immediate {
            weight: 2.5,
            priority: 4
        })
    );
}

#[test]
fn builtin_lpn_backend_handles_extension_under_approx_and_unknown_places() {
    let backend = BuiltinLpnBackend::default();

    let mut builder = UniversalBuilder::new();
    let s = builder.add_marked_place(
        "s",
        UniversalPlace::labeled("Start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let e = builder.add_marked_place(
        "e",
        UniversalPlace::labeled("End").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t = builder.add_labeled_transition("t", "finish");
    builder.add_input(s, t, 1);
    builder.add_output(t, e, 1);

    let base_model = builder.build_model();
    let mut ext_model = base_model.clone();
    ext_model.degradations.record(
        "annotate",
        None,
        ApproximationKind::Extension,
        "added non-semantic metadata",
    );
    assert_eq!(
        backend.verify(&ext_model, &QuerySpec::DeadlockFreedom).verdict,
        BackendVerdict::Satisfied
    );
    assert_eq!(
        backend
            .verify(
                &ext_model,
                &QuerySpec::ReachableMarking {
                    required_tokens: BTreeMap::from([(e, 1)]),
                },
            )
            .verdict,
        BackendVerdict::Satisfied
    );
    assert_eq!(
        backend
            .verify(&ext_model, &QuerySpec::PlaceBound { place: e })
            .verdict,
        BackendVerdict::Satisfied
    );

    let mut under_model = base_model;
    under_model.degradations.record(
        "restrict",
        None,
        ApproximationKind::UnderApprox,
        "restricted firing subset",
    );
    let hit = backend.verify(
        &under_model,
        &QuerySpec::ReachableMarking {
            required_tokens: BTreeMap::from([(e, 1)]),
        },
    );
    assert_eq!(hit.verdict, BackendVerdict::Satisfied);
    assert_eq!(hit.witness.len(), 1);
    assert_eq!(
        backend
            .verify(
                &under_model,
                &QuerySpec::ReachableMarking {
                    required_tokens: BTreeMap::from([(e, 2)]),
                },
            )
            .verdict,
        BackendVerdict::Unknown
    );
    assert_eq!(
        backend.verify(&under_model, &QuerySpec::DeadlockFreedom).verdict,
        BackendVerdict::Unknown
    );
    assert_eq!(
        backend
            .verify(&under_model, &QuerySpec::PlaceBound { place: e })
            .verdict,
        BackendVerdict::Unknown
    );

    assert_eq!(
        backend
            .verify(
                &ext_model,
                &QuerySpec::ReachableMarking {
                    required_tokens: BTreeMap::from([(unipn::PlaceId(99), 1)]),
                },
            )
            .verdict,
        BackendVerdict::Unsupported
    );
}

#[test]
fn oris_import_derives_default_interval_from_distribution_support() {
    let xml = r#"<tpn>
  <place id="p0" label="P0" marking="1"/>
  <transition id="t_det" label="det" policy="ENABLING">
    <distribution type="DET" delay="4"/>
  </transition>
  <transition id="t_uni" label="uni" policy="ENABLING">
    <distribution type="UNI" lo="1" hi="5"/>
  </transition>
  <arc place="p0" transition="t_det" type="input" weight="1"/>
  <arc place="p0" transition="t_uni" type="input" weight="1"/>
</tpn>"#;
    let (model, _, _) = OrisCodec.import(xml).unwrap();
    assert_eq!(
        model.net.transitions[0].kind.timing.as_ref().unwrap().interval,
        Interval::closed(4, 4)
    );
    assert_eq!(
        model.net.transitions[1].kind.timing.as_ref().unwrap().interval,
        Interval::closed(1, 5)
    );
}
