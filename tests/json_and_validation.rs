use unipn::analysis::invariants::{FarkasLimits, InvariantStatus, p_invariant_status, p_semiflows};
use unipn::{
    ArcDataSpec, ArcDir, ArcTiming, BackendResult, BackendVerdict, BoolExpr, BugKind,
    BuiltinLpnBackend, CapacityPolicy, ClockPolicy, CmpOp, CodecError, ColorSort, ControlSub,
    DataStoreSpec, DataVal, Distribution, Expr, ExternalCodec, Interval, Marking,
    ObligationReport, OrisCodec, PlaceId, PlaceRoleTag, PnBackend, PnmlCodec, ProfileFlag,
    QuerySpec, RomeoCodec, StutteringResult, TapaalCodec, TimingSpec, TokenBag, TokenInit,
    TransitionDataSpec, TransitionId, UNIPN_MODEL_SCHEMA, UNIPN_REPORT_SCHEMA, UnipnJsonEnvelope,
    UnipnReportEnvelope, UniversalArc, UniversalBuilder, UniversalModel, UniversalNet,
    UniversalPlace, UniversalTransition, Val, ValidationError, VarUpdate,
};

fn build_full_profile_model() -> UniversalModel {
    let mut b = UniversalBuilder::new();
    let p0 = b.add_bag_place(
        "p0",
        UniversalPlace::labeled("Ready")
            .with_role(PlaceRoleTag::Control(ControlSub::FunctionStart))
            .with_color_sort(ColorSort::Int {
                domain: Some((0, 4)),
            })
            .with_capacity(Some(2), CapacityPolicy::Reject),
        TokenBag::singleton(DataVal::int(0)),
    );
    let p1 = b.add_marked_place(
        "p1",
        UniversalPlace::labeled("Wait")
            .with_role(PlaceRoleTag::Resource)
            .with_color_sort(ColorSort::Enum(vec!["A".into(), "B".into()])),
        0,
    );
    let p2 = b.add_marked_place(
        "p2",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );

    let guard = BoolExpr::Cmp {
        op: CmpOp::Lt,
        lhs: Box::new(Expr::Ref("x".into())),
        rhs: Box::new(Expr::Lit(Val::int(3))),
    };
    let mut update = VarUpdate::new();
    update.insert("x".into(), Expr::Lit(Val::int(1)));

    let timing = TimingSpec::interval(Interval::closed(1, 3))
        .with_policy(ClockPolicy::AgeMemory)
        .with_core(Some(1))
        .with_urgent(true)
        .with_distribution(Distribution::Deterministic { delay: 2.0 });

    let data = TransitionDataSpec::default()
        .with_guard(guard.clone())
        .with_guard_expr("x < 3")
        .with_update(update.clone());

    let t0 = b.add_transition(
        "t0",
        UniversalTransition::labeled("step")
            .with_priority(5)
            .with_timing(timing)
            .with_data(data),
    );
    b.add_arc(
        p0,
        t0,
        ArcDir::Input,
        1,
        UniversalArc::default()
            .with_timing(ArcTiming::age(Interval::closed(0, 2)))
            .with_data(ArcDataSpec::guard(guard)),
    );
    b.add_arc(
        p1,
        t0,
        ArcDir::Broadcast { to: p2 },
        1,
        UniversalArc::default().with_data(ArcDataSpec::arc_expr("1`A")),
    );
    b.add_output(t0, p2, 1);

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("x".into(), DataVal::int(0));
    store.domains.insert("x".into(), (0, 4));
    let model = b.build_model().with_data_store(store);

    for flag in ProfileFlag::ALL {
        if *flag == ProfileFlag::Parametric {
            continue;
        }
        assert!(
            model.profiles.contains(*flag),
            "expected profile flag {flag:?} to be active"
        );
    }
    model
}

#[test]
fn validate_accepts_full_profile_model_and_reports_every_error_variant() {
    let valid = build_full_profile_model();
    assert_eq!(valid.validate(), Ok(()));
    assert!(valid.validate_all().is_empty());

    // Over-capacity initial marking is intentionally allowed.
    let mut over_cap = UniversalBuilder::new();
    over_cap.add_bounded_place("p", "p", 5, 1, CapacityPolicy::Clamp);
    assert!(over_cap.build_model().validate().is_ok());

    // PlaceIdMismatch
    let mut m = valid.clone();
    m.net.places[0].id = PlaceId(9);
    assert!(
        m.validate_all()
            .contains(&ValidationError::PlaceIdMismatch {
                index: 0,
                actual: PlaceId(9)
            })
    );

    // TransitionIdMismatch
    let mut m = valid.clone();
    m.net.transitions[0].id = TransitionId(4);
    assert!(
        m.validate_all()
            .contains(&ValidationError::TransitionIdMismatch {
                index: 0,
                actual: TransitionId(4)
            })
    );

    // MarkingLengthMismatch
    let mut m = valid.clone();
    m.initial = Marking::new(vec![TokenInit::Count(1)]);
    assert!(
        m.validate_all()
            .contains(&ValidationError::MarkingLengthMismatch {
                expected: 3,
                actual: 1
            })
    );

    // UnknownArcPlace, UnknownArcTransition, UnknownBroadcastTarget, ZeroArcWeight, InvalidArcTiming
    let mut bad_net = UniversalNet::new();
    bad_net.add_place("p0", UniversalPlace::labeled("p0"));
    bad_net.add_transition("t0", UniversalTransition::labeled("t0"));
    bad_net.add_arc(PlaceId(7), TransitionId(0), ArcDir::Input, 1, UniversalArc::default());
    bad_net.add_arc(PlaceId(0), TransitionId(8), ArcDir::Output, 1, UniversalArc::default());
    bad_net.add_arc(
        PlaceId(0),
        TransitionId(0),
        ArcDir::Broadcast { to: PlaceId(9) },
        0,
        UniversalArc::default(),
    );
    bad_net.add_arc(
        PlaceId(0),
        TransitionId(0),
        ArcDir::Read,
        0,
        UniversalArc::default().with_timing(ArcTiming::age(Interval::right_open(2, 2))),
    );
    let bad = UniversalModel::new(bad_net, Marking::new(vec![TokenInit::Count(0)]));
    let errs = bad.validate_all();
    assert!(errs.contains(&ValidationError::UnknownArcPlace {
        arc_index: 0,
        place: PlaceId(7),
        num_places: 1
    }));
    assert!(errs.contains(&ValidationError::UnknownArcTransition {
        arc_index: 1,
        transition: TransitionId(8),
        num_transitions: 1
    }));
    assert!(errs.contains(&ValidationError::UnknownBroadcastTarget {
        arc_index: 2,
        target: PlaceId(9),
        num_places: 1
    }));
    assert!(errs.contains(&ValidationError::ZeroArcWeight { arc_index: 3 }));
    assert!(errs.contains(&ValidationError::InvalidArcTiming { arc_index: 3 }));

    // InvalidPlaceColorSort
    let mut m = valid.clone();
    m.net.places[0].kind.color_sort = Some(ColorSort::Enum(vec![]));
    assert!(
        m.validate_all()
            .contains(&ValidationError::InvalidPlaceColorSort { place: PlaceId(0) })
    );

    // InvalidTransitionTiming
    let mut m = valid.clone();
    m.net.transitions[0].kind.timing = Some(TimingSpec::interval(Interval::right_open(3, 3)));
    assert!(
        m.validate_all().iter().any(|e| matches!(
            e,
            ValidationError::InvalidTransitionTiming {
                transition: TransitionId(0),
                ..
            }
        ))
    );

    // InvalidDataDomain
    let mut m = valid.clone();
    m.data_store.domains.insert("bad".into(), (5, 2));
    assert!(
        m.validate_all()
            .contains(&ValidationError::InvalidDataDomain {
                var: "bad".into(),
                lo: 5,
                hi: 2
            })
    );

    // InvalidParamSort & UnknownSymbolicCapacityPlace
    let mut m = valid;
    m.param_spec
        .declare("bad_p", ColorSort::Enum(vec![]), None);
    m.param_spec
        .symbolic_capacities
        .insert(PlaceId(12), Expr::const_int(3));
    let perrs = m.validate_all();
    assert!(perrs.contains(&ValidationError::InvalidParamSort {
        param: "bad_p".into()
    }));
    assert!(perrs.contains(&ValidationError::UnknownSymbolicCapacityPlace {
        place: PlaceId(12),
        num_places: 3
    }));
}

#[test]
fn xml_codecs_reject_deep_nesting_without_stack_overflow() {
    let deep = format!("{}{}", "<a>".repeat(300), "</a>".repeat(300));
    let codecs: [&dyn ExternalCodec; 4] = [&PnmlCodec, &RomeoCodec, &TapaalCodec, &OrisCodec];
    for codec in codecs {
        let err = codec.import(&deep).expect_err("deep XML must fail cleanly");
        assert!(
            matches!(err, CodecError::ParseError { .. }),
            "expected ParseError for {}, got {err:?}",
            codec.format_id()
        );
    }
}

#[test]
fn report_envelope_round_trips_analysis_results() {
    let mut b = UniversalBuilder::new();
    let p0 = b.add_labeled_place("p0", "p0", 1);
    let p1 = b.add_labeled_place("p1", "p1", 0);
    let t0 = b.add_labeled_transition("t0", "t0");
    b.add_input(p0, t0, 1);
    b.add_output(t0, p1, 1);
    let t1 = b.add_labeled_transition("t1", "t1");
    b.add_input(p1, t1, 1);
    let model = b.build_model();

    let backend_res = BuiltinLpnBackend::default().verify(&model, &QuerySpec::DeadlockFreedom);
    let env = UnipnReportEnvelope::new("backend", backend_res.clone());
    assert_eq!(env.schema, UNIPN_REPORT_SCHEMA);
    let raw = serde_json::to_string(&env).unwrap();
    let back: UnipnReportEnvelope<BackendResult> = serde_json::from_str(&raw).unwrap();
    assert_eq!(back, env);
    assert_eq!(back.payload.verdict, BackendVerdict::Satisfied);

    let ob = ObligationReport {
        ok: true,
        inconclusive: false,
        checks_run: vec![BugKind::Deadlock],
        violations: vec![],
    };
    let ob_env = UnipnReportEnvelope::new("obligations", ob);
    let ob_back: UnipnReportEnvelope<ObligationReport> =
        serde_json::from_str(&serde_json::to_string(&ob_env).unwrap()).unwrap();
    assert_eq!(ob_back, ob_env);

    let stut: StutteringResult<String> = StutteringResult {
        simulated: true,
        simulation_witness: None,
        deadlocked_impl_states: vec![],
        spec_has_deadlock: false,
        lock_divergences: vec![],
    };
    let stut_env = UnipnReportEnvelope::new("refinement", stut);
    let stut_back: UnipnReportEnvelope<StutteringResult<String>> =
        serde_json::from_str(&serde_json::to_string(&stut_env).unwrap()).unwrap();
    assert_eq!(stut_back, stut_env);

    let mut inv_b = UniversalBuilder::new();
    let a = inv_b.add_labeled_place("a", "a", 1);
    let c = inv_b.add_labeled_place("c", "c", 0);
    let tx = inv_b.add_labeled_transition("tx", "tx");
    let ty = inv_b.add_labeled_transition("ty", "ty");
    inv_b.add_input(a, tx, 1);
    inv_b.add_output(tx, c, 1);
    inv_b.add_input(c, ty, 1);
    inv_b.add_output(ty, a, 1);
    let inv_m = inv_b.build_model();
    let flows = p_semiflows(&inv_m.net, FarkasLimits::default()).unwrap();
    assert_eq!(flows.len(), 1);
    let status = p_invariant_status(&inv_m.net, &flows[0], &inv_m.initial);
    assert_eq!(status, InvariantStatus::Holds);
    let flow_env = UnipnReportEnvelope::new("p_semiflow", flows[0].clone());
    let flow_back: UnipnReportEnvelope<unipn::analysis::invariants::PSemiflow> =
        serde_json::from_str(&serde_json::to_string(&flow_env).unwrap()).unwrap();
    assert_eq!(flow_back, flow_env);
    let status_env = UnipnReportEnvelope::new("p_invariant_status", status);
    let status_back: UnipnReportEnvelope<InvariantStatus> =
        serde_json::from_str(&serde_json::to_string(&status_env).unwrap()).unwrap();
    assert_eq!(status_back, status_env);

    // Ensure UnipnJsonEnvelope schema constant is usable even without feature `json`.
    let model_env = UnipnJsonEnvelope::new(model);
    assert_eq!(model_env.schema, UNIPN_MODEL_SCHEMA);
}

#[cfg(feature = "json")]
#[test]
fn json_codec_lossless_round_trip_and_rejection_cases() {
    use unipn::{JsonCodec, UnipnProfile};

    let codec = JsonCodec;
    let model = build_full_profile_model();
    assert_eq!(codec.format_id(), "json");
    assert_eq!(codec.native_profiles(), ProfileFlag::ALL.iter().copied().fold(UnipnProfile::default(), |acc, f| acc | f));

    let (json, export_map, export_deg) = codec.export(&model).unwrap();
    assert!(export_deg.is_exact());
    assert!(json.contains(UNIPN_MODEL_SCHEMA));

    let (imported, import_map, import_deg) = codec.import(&json).unwrap();
    assert!(import_deg.is_exact());
    assert_eq!(imported, model);
    assert_eq!(export_map, import_map);

    // Wrong schema version rejected.
    let bad_schema = json.replace(UNIPN_MODEL_SCHEMA, "unipn-model/99");
    assert!(matches!(
        codec.import(&bad_schema),
        Err(CodecError::ParseError { format: "json", .. })
    ));

    // Malformed JSON rejected.
    assert!(matches!(
        codec.import("{not valid json"),
        Err(CodecError::ParseError { format: "json", .. })
    ));

    // Invalid model rejected on export.
    let mut bad_export = model.clone();
    bad_export.initial = Marking::new(vec![]);
    assert!(matches!(
        codec.export(&bad_export),
        Err(CodecError::InvalidModel { .. })
    ));

    // Structurally corrupt model rejected on import.
    let mut corrupt = model;
    corrupt.initial = Marking::new(vec![TokenInit::Count(1)]);
    let corrupt_json = serde_json::to_string(&UnipnJsonEnvelope::new(corrupt)).unwrap();
    assert!(matches!(
        codec.import(&corrupt_json),
        Err(CodecError::ParseError { format: "json", .. })
    ));
}
