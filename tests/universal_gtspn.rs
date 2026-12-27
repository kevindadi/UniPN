use unipn::net::ArcDir;
use unipn::{
    AnalysisConfig, ApproximationKind, ArcTiming, CapacityPolicy, ClockPolicy, Distribution,
    DistributionError, INF, Interval, Marking, ProfileFlag, Tag, TimeInterval, TimedBuilder,
    TimedPlaceKind, TimedTransitionKind, TimingSpec, TpnBuilder, TpnNet, TpnTransition,
    UnipnProfile, UniversalBuilder, UniversalModel, UniversalNet, UpperBound,
    time_interval_to_interval,
};

#[test]
fn distribution_validation_and_support_enclosures() {
    let imm = Distribution::Immediate {
        weight: 2.5,
        priority: 7,
    };
    assert_eq!(
        imm.support_enclosure().unwrap(),
        (Interval::closed(0, 0), ApproximationKind::Exact)
    );

    let det_int = Distribution::Deterministic { delay: 4.0 };
    assert_eq!(
        det_int.support_enclosure().unwrap(),
        (Interval::closed(4, 4), ApproximationKind::Exact)
    );

    let det_frac = Distribution::Deterministic { delay: 2.3 };
    assert_eq!(
        det_frac.support_enclosure().unwrap(),
        (Interval::closed(2, 3), ApproximationKind::OverApprox)
    );

    let exp = Distribution::Exponential { rate: 1.5 };
    assert_eq!(
        exp.support_enclosure().unwrap(),
        (
            Interval {
                lower: 0,
                lower_open: true,
                upper: UpperBound::Infinity,
            },
            ApproximationKind::Exact
        )
    );

    let uni_int = Distribution::Uniform { lo: 1.0, hi: 5.0 };
    assert_eq!(
        uni_int.support_enclosure().unwrap(),
        (Interval::closed(1, 5), ApproximationKind::Exact)
    );

    let uni_frac = Distribution::Uniform { lo: 1.2, hi: 4.8 };
    assert_eq!(
        uni_frac.support_enclosure().unwrap(),
        (Interval::closed(1, 5), ApproximationKind::OverApprox)
    );

    let erlang = Distribution::Erlang {
        stages: 3,
        rate: 0.5,
    };
    assert_eq!(
        erlang.support_enclosure().unwrap(),
        (
            Interval {
                lower: 0,
                lower_open: true,
                upper: UpperBound::Infinity,
            },
            ApproximationKind::Exact
        )
    );

    let poly = Distribution::ExpPolynomial {
        support: Interval::left_open(1, 6),
        formula: "1 - exp(-x)".to_string(),
    };
    assert_eq!(
        poly.support_enclosure().unwrap(),
        (Interval::left_open(1, 6), ApproximationKind::Exact)
    );

    let general = Distribution::General {
        support: Interval::right_open(2, 5),
        kind: "weibull".to_string(),
        params_json: "{\"k\":2}".to_string(),
    };
    assert_eq!(general.support().unwrap(), Interval::right_open(2, 5));

    // Invalid parameter boundaries.
    assert_eq!(
        Distribution::Immediate {
            weight: f64::NAN,
            priority: 0
        }
        .validate(),
        Err(DistributionError::NonFiniteParameter { field: "weight" })
    );
    assert_eq!(
        Distribution::Immediate {
            weight: 0.0,
            priority: 0
        }
        .validate(),
        Err(DistributionError::NonPositiveParameter { field: "weight" })
    );
    assert_eq!(
        Distribution::Deterministic { delay: -0.5 }.validate(),
        Err(DistributionError::NegativeParameter { field: "delay" })
    );
    assert_eq!(
        Distribution::Deterministic {
            delay: f64::INFINITY
        }
        .validate(),
        Err(DistributionError::NonFiniteParameter { field: "delay" })
    );
    assert_eq!(
        Distribution::Deterministic {
            delay: u64::MAX as f64
        }
        .validate(),
        Err(DistributionError::OutOfRange { field: "delay" })
    );
    assert_eq!(
        Distribution::Exponential { rate: -1.0 }.validate(),
        Err(DistributionError::NonPositiveParameter { field: "rate" })
    );
    assert_eq!(
        Distribution::Uniform { lo: 3.0, hi: 2.0 }.validate(),
        Err(DistributionError::InvalidBounds)
    );
    assert_eq!(
        Distribution::Erlang {
            stages: 0,
            rate: 1.0
        }
        .validate(),
        Err(DistributionError::ZeroStages)
    );
    assert_eq!(
        Distribution::General {
            support: Interval {
                lower: 2,
                lower_open: true,
                upper: UpperBound::Finite {
                    value: 2,
                    open: false
                }
            },
            kind: "empty".to_string(),
            params_json: "{}".to_string(),
        }
        .validate(),
        Err(DistributionError::InvalidBounds)
    );
}

#[test]
fn tpn_net_lift_and_round_trip_are_exact() {
    let mut tb: TpnBuilder<String, String> = TpnBuilder::new();
    let p0 = tb.add_marked_place("p0", Tag("Idle".to_string()), 1);
    let p1 = tb.add_place("p1", Tag("Active".to_string()));
    let t0 = tb.add_transition(
        "t0",
        TpnTransition::new("tick".to_string(), Interval::left_open(1, 5)),
    );
    tb.add_input_arc(p0, t0, 1);
    tb.add_output_arc(p1, t0, 1);
    tb.add_arc(p0, t0, ArcDir::Read, 1, ());
    let (tpn, init): (TpnNet<String, String>, Marking) = tb.build();

    let model = UniversalModel::from_tpn(&tpn, init.clone());
    assert!(model.profiles.contains(ProfileFlag::Pt));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.profiles.contains(ProfileFlag::Time));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));
    assert!(!model.profiles.has_stochastic());
    assert!(model.degradations.is_exact());
    assert_eq!(UniversalNet::from(&tpn), model.net);
    assert_eq!(UniversalModel::from((&tpn, init.clone())), model);

    let (rt_tpn, rt_init, report) = model.to_tpn_net();
    assert!(report.is_exact());
    assert_eq!(rt_tpn, tpn);
    assert_eq!(rt_init, init);
}

#[test]
fn timed_net_lift_preserves_discrete_endpoints_policy_core_priority_and_saturation() {
    assert_eq!(
        time_interval_to_interval(TimeInterval {
            earliest: 0,
            latest: 5,
            left_open: true,
            right_open: false,
        }),
        Ok(Interval::closed(1, 5))
    );
    assert_eq!(
        time_interval_to_interval(TimeInterval {
            earliest: 2,
            latest: INF,
            left_open: false,
            right_open: true,
        }),
        Ok(Interval::unbounded(2))
    );
    assert_eq!(
        time_interval_to_interval(TimeInterval {
            earliest: INF,
            latest: INF,
            left_open: true,
            right_open: true,
        }),
        Err(DistributionError::InvalidBounds)
    );
    assert_eq!(
        time_interval_to_interval(TimeInterval {
            earliest: -1,
            latest: 2,
            left_open: false,
            right_open: false,
        }),
        Err(DistributionError::InvalidBounds)
    );

    let mut tb = TimedBuilder::new();
    let p0 = tb.add_marked_place(
        "p0",
        TimedPlaceKind {
            capacity: Some(3),
            saturate: true,
        },
        1,
    );
    let p1 = tb.add_place(
        "p1",
        TimedPlaceKind {
            capacity: None,
            saturate: false,
        },
    );
    let t0 = tb.add_transition(
        "t0",
        TimedTransitionKind {
            interval: TimeInterval {
                earliest: 0,
                latest: 4,
                left_open: true,
                right_open: true,
            },
            priority: 9,
            core: 2,
            suspendable: true,
        },
    );
    tb.add_arc(p0, t0, ArcDir::Input, 1, ());
    tb.add_arc(p1, t0, ArcDir::Output, 1, ());
    let (timed, state) = tb.build();

    let model = UniversalModel::try_from_timed(&timed, state.clone()).unwrap();
    assert!(model.degradations.is_exact());
    assert!(model.profiles.contains(ProfileFlag::Time));
    assert!(model.profiles.contains(ProfileFlag::Priority));

    let up0 = &model.net.place(p0).unwrap().kind;
    assert_eq!(up0.capacity, Some(3));
    assert_eq!(up0.capacity_policy, CapacityPolicy::Clamp);
    assert!(up0.saturate);

    let ut0 = &model.net.transition(t0).unwrap().kind;
    assert_eq!(ut0.priority, 9);
    let timing = ut0.timing.as_ref().unwrap();
    assert_eq!(timing.interval, Interval::closed(1, 3));
    assert_eq!(timing.core, Some(2));
    assert_eq!(timing.policy, ClockPolicy::AgeMemory);
    assert_eq!(model.initial, state.marking);
}

#[test]
fn forget_stochastic_timing_and_lpn_clear_payloads_and_accumulate_reports() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "Ready", 1);
    let p1 = builder.add_labeled_place("p1", "Done", 0);
    let t0 = builder
        .add_stochastic_transition(
            "t0",
            "work",
            Distribution::Uniform { lo: 1.0, hi: 4.0 },
        )
        .unwrap();
    builder.add_timed_input(p0, t0, 1, Interval::closed(0, 10));
    builder.add_output(t0, p1, 1);

    let model = builder.build_model();
    assert!(model.profiles.has_timing());
    assert!(model.profiles.has_stochastic());
    assert!(model.profiles.contains(ProfileFlag::ArcTime));

    let (no_stoch, r1) = model.forget_stochastic();
    assert!(!no_stoch.profiles.has_stochastic());
    assert!(no_stoch.profiles.contains(ProfileFlag::Time));
    assert!(no_stoch.profiles.contains(ProfileFlag::ArcTime));
    assert_eq!(
        no_stoch.net.transition(t0).unwrap().kind.timing.as_ref().unwrap().distribution,
        None
    );
    assert_eq!(
        no_stoch.net.transition(t0).unwrap().kind.timing.as_ref().unwrap().interval,
        Interval::closed(1, 4)
    );
    assert_eq!(r1.entries.len(), 1);
    assert_eq!(r1.entries[0].dropped_profile, Some(ProfileFlag::Stochastic));

    let (untimed, r2) = no_stoch.forget_timing();
    assert!(!untimed.profiles.has_timing());
    assert!(!untimed.profiles.has_stochastic());
    assert!(untimed.net.transition(t0).unwrap().kind.timing.is_none());
    assert!(untimed.net.arcs().iter().all(|a| a.kind.timing.is_none()));
    assert_eq!(r2.entries.len(), 2);
    assert_eq!(untimed.degradations.entries.len(), 3);

    // Calling forget_to_lpn directly clears timing, arc timing, stochastic, and data flags once.
    let mut full = model.clone();
    full.profiles |= ProfileFlag::Data;
    let (lpn, r_lpn) = full.forget_to_lpn();
    assert!(lpn.profiles.is_lpn_subset());
    assert!(lpn.net.transition(t0).unwrap().kind.timing.is_none());
    assert!(lpn.net.arcs().iter().all(|a| a.kind.timing.is_none()));
    assert_eq!(r_lpn.entries.len(), 4);
    assert_eq!(lpn.degradations, r_lpn);

    let graph = lpn.explore_lpn(&AnalysisConfig::default());
    assert_eq!(graph.state_count(), 2);
    assert_eq!(graph.edge_count(), 1);
}

#[test]
fn to_tpn_net_reports_all_unsupported_gtspn_and_lpn_extensions() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_bounded_place("p0", "P0", 1, 2, CapacityPolicy::Clamp);
    let p1 = builder.add_bounded_place("p1", "P1", 0, 1, CapacityPolicy::Reject);
    let timing = TimingSpec::interval(Interval::closed(1, 3))
        .with_core(Some(0))
        .with_policy(ClockPolicy::Resampling)
        .with_urgent(true)
        .with_distribution(Distribution::Exponential { rate: 2.0 });
    let t0 = builder.add_timed_transition("t0", "step", timing);
    builder.net_mut().transitions[t0.index()].kind.priority = 5;
    builder.add_timed_input(p0, t0, 1, Interval::closed(0, 2));
    builder.add_broadcast(p0, t0, p1);
    let mut model = builder.build_model();
    model.profiles |= ProfileFlag::Color;

    let (_, _, report) = model.to_tpn_net();
    assert_eq!(report.overall_kind(), ApproximationKind::Incomplete);
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Stochastic))
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Color))
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Priority))
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::ArcTime))
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.detail.contains("AgeMemory/Resampling"))
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.detail.contains("core bindings"))
    );
    assert!(report.entries.iter().any(|e| e.detail.contains("urgency")));
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.detail.contains("rejecting place capacities"))
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.detail.contains("clamping place capacities"))
    );
    assert!(
        report
            .entries
            .iter()
            .any(|e| e.detail.contains("broadcast arcs"))
    );
}

#[test]
fn gtspn_model_serde_json_round_trip() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "Ready", 1);
    let p1 = builder.add_labeled_place("p1", "Done", 0);
    let t0 = builder
        .add_stochastic_transition(
            "t0",
            "imm",
            Distribution::Immediate {
                weight: 3.0,
                priority: 4,
            },
        )
        .unwrap();
    builder.net_mut().transitions[t0.index()]
        .kind
        .timing
        .as_mut()
        .unwrap()
        .policy = ClockPolicy::AgeMemory;
    builder.add_arc(
        p0,
        t0,
        ArcDir::Input,
        1,
        unipn::UniversalArc::default().with_timing(ArcTiming::age(Interval::closed(0, 5))),
    );
    builder.add_output(t0, p1, 1);

    let mut model = builder.build_model();
    model.profiles =
        UnipnProfile::LPN | ProfileFlag::Priority | ProfileFlag::Time | ProfileFlag::ArcTime | ProfileFlag::Stochastic;

    let json = serde_json::to_string_pretty(&model).unwrap();
    assert!(json.contains("\"AgeMemory\""));
    assert!(json.contains("\"Immediate\""));
    assert!(json.contains("\"ArcTime\""));
    assert!(json.contains("\"Stochastic\""));

    let decoded: UniversalModel = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, model);
}

#[test]
fn immediate_priority_sync_and_forget_priorities_clears_embedded_priority() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "Ready", 1);
    let p1 = builder.add_labeled_place("p1", "Done", 0);
    let (timing, _) = TimingSpec::from_distribution(Distribution::Immediate {
        weight: 2.0,
        priority: 8,
    })
    .unwrap();
    let t0 = builder.add_timed_transition("t0", "imm", timing);
    builder.add_input(p0, t0, 1);
    builder.add_output(t0, p1, 1);

    let model = builder.build_model();
    assert_eq!(model.net.transition(t0).unwrap().kind.priority, 8);
    assert!(model.profiles.has_priority());

    let (no_stoch, r_stoch) = model.forget_stochastic();
    assert_eq!(no_stoch.net.transition(t0).unwrap().kind.priority, 8);
    assert!(no_stoch.profiles.has_priority());
    assert_eq!(
        no_stoch.net.transition(t0).unwrap().kind.timing.as_ref().unwrap().distribution,
        None
    );
    assert_eq!(r_stoch.overall_kind(), ApproximationKind::OverApprox);

    let (no_prio, r_prio) = model.forget_priorities();
    assert_eq!(no_prio.net.transition(t0).unwrap().kind.priority, 0);
    assert!(!no_prio.profiles.has_priority());
    assert_eq!(
        no_prio.net.transition(t0).unwrap().kind.timing.as_ref().unwrap().distribution,
        Some(Distribution::Immediate {
            weight: 2.0,
            priority: 0
        })
    );
    assert_eq!(r_prio.overall_kind(), ApproximationKind::OverApprox);

    // Direct struct mutation bypassing builder: forget_stochastic preserves embedded priority.
    let mut bypassed = model.clone();
    bypassed.net.transitions[t0.index()].kind.priority = 0;
    bypassed.profiles.remove(ProfileFlag::Priority);
    bypassed.net.transitions[t0.index()]
        .kind
        .timing
        .as_mut()
        .unwrap()
        .distribution = Some(Distribution::Immediate {
        weight: 1.0,
        priority: 6,
    });
    let (preserved, _) = bypassed.forget_stochastic();
    assert_eq!(preserved.net.transition(t0).unwrap().kind.priority, 6);
    assert!(preserved.profiles.has_priority());
}

#[test]
fn invalid_distribution_or_interval_degrades_as_incomplete_and_inf_earliest_rejected() {
    assert_eq!(
        time_interval_to_interval(TimeInterval {
            earliest: INF,
            latest: INF,
            left_open: false,
            right_open: false,
        }),
        Err(DistributionError::InvalidBounds)
    );

    let empty = Interval {
        lower: 3,
        lower_open: true,
        upper: UpperBound::Finite {
            value: 3,
            open: false,
        },
    };
    assert_eq!(
        TimingSpec::interval(empty).validate(),
        Err(DistributionError::InvalidBounds)
    );

    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "P0", 1);
    let timing = TimingSpec::interval(Interval::closed(0, 1))
        .with_distribution(Distribution::Exponential { rate: -1.0 });
    let t0 = builder.add_timed_transition("t0", "bad", timing);
    builder.add_input(p0, t0, 1);

    let (_, report) = builder.build_model().forget_stochastic();
    assert_eq!(report.overall_kind(), ApproximationKind::Incomplete);
}

#[test]
fn empty_arc_timing_does_not_emit_spurious_degradation_and_try_from_timed_matches() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "Ready", 1);
    let p1 = builder.add_labeled_place("p1", "Done", 0);
    let t0 = builder.add_timed_transition("t0", "go", TimingSpec::interval(Interval::closed(1, 2)));
    builder.add_arc(
        p0,
        t0,
        ArcDir::Input,
        1,
        unipn::UniversalArc::default().with_timing(ArcTiming { age_interval: None }),
    );
    builder.add_output(t0, p1, 1);
    let model = builder.build_model();

    assert!(!model.profiles.contains(ProfileFlag::ArcTime));
    let (untimed, forget_report) = model.forget_timing();
    assert!(untimed.net.arcs().iter().all(|a| a.kind.timing.is_none()));
    assert!(
        forget_report
            .entries
            .iter()
            .all(|e| e.dropped_profile != Some(ProfileFlag::ArcTime))
    );

    let (_, _, tpn_report) = model.to_tpn_net();
    assert!(tpn_report.is_exact());

    let mut tb = TimedBuilder::new();
    let tp0 = tb.add_marked_place(
        "p0",
        TimedPlaceKind {
            capacity: Some(2),
            saturate: false,
        },
        1,
    );
    let tt0 = tb.add_transition(
        "t0",
        TimedTransitionKind {
            interval: TimeInterval::closed(1, 3),
            priority: 2,
            core: 0,
            suspendable: false,
        },
    );
    tb.add_arc(tp0, tt0, ArcDir::Input, 1, ());
    let (timed, state) = tb.build();
    let expected = UniversalModel::try_from_timed(&timed, state.clone()).unwrap();
    assert_eq!(UniversalNet::try_from(&timed).unwrap(), expected.net);
    assert_eq!(UniversalModel::try_from((&timed, state)).unwrap(), expected);
}
