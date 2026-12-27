use unipn::{
    ApproximationKind, ArcTiming, CapacityPolicy, ClockPolicy, Distribution, DistributionError,
    Interval, ProfileFlag, TimingSpec, UnipnProfile, UniversalBuilder, UniversalModel, UpperBound,
};

#[test]
fn distribution_validation_and_support_enclosures() {
    assert_eq!(
        Distribution::Immediate {
            weight: 2.5,
            priority: 7,
        }
        .support_enclosure()
        .unwrap(),
        (Interval::closed(0, 0), ApproximationKind::Exact)
    );
    assert_eq!(
        Distribution::Deterministic { delay: 4.0 }
            .support_enclosure()
            .unwrap(),
        (Interval::closed(4, 4), ApproximationKind::Exact)
    );
    assert_eq!(
        Distribution::Deterministic { delay: 2.3 }
            .support_enclosure()
            .unwrap(),
        (Interval::closed(2, 3), ApproximationKind::OverApprox)
    );
    assert_eq!(
        Distribution::Exponential { rate: 1.5 }
            .support_enclosure()
            .unwrap(),
        (
            Interval {
                lower: 0,
                lower_open: true,
                upper: UpperBound::Infinity,
            },
            ApproximationKind::Exact
        )
    );
    assert_eq!(
        Distribution::Uniform { lo: 1.2, hi: 4.8 }
            .support_enclosure()
            .unwrap(),
        (Interval::closed(1, 5), ApproximationKind::OverApprox)
    );
    assert_eq!(
        Distribution::Erlang {
            stages: 3,
            rate: 0.5,
        }
        .support_enclosure()
        .unwrap(),
        (
            Interval {
                lower: 0,
                lower_open: true,
                upper: UpperBound::Infinity,
            },
            ApproximationKind::Exact
        )
    );
    assert!(matches!(
        Distribution::Exponential { rate: 0.0 }.validate(),
        Err(DistributionError::NonPositiveParameter { .. })
    ));
    assert!(matches!(
        Distribution::Erlang {
            stages: 0,
            rate: 1.0,
        }
        .validate(),
        Err(DistributionError::ZeroStages)
    ));
    assert!(matches!(
        Distribution::Uniform { lo: 4.0, hi: 2.0 }.validate(),
        Err(DistributionError::InvalidBounds)
    ));
}

#[test]
fn forget_stochastic_timing_priorities_and_to_timed_skeleton() {
    let mut b = UniversalBuilder::new();
    let p0 = b.add_bounded_place("p0", "P0", 1, 1, CapacityPolicy::Clamp);
    let p1 = b.add_labeled_place("p1", "P1", 0);
    let t_imm = b
        .add_stochastic_transition(
            "t_imm",
            "imm",
            Distribution::Immediate {
                weight: 1.0,
                priority: 5,
            },
        )
        .unwrap();
    let t_exp = b.add_timed_transition(
        "t_exp",
        "exp",
        TimingSpec::interval(Interval::closed(1, 3))
            .with_policy(ClockPolicy::AgeMemory)
            .with_core(Some(2))
            .with_urgent(true),
    );
    b.add_timed_input(p0, t_imm, 1, Interval::closed(0, 2));
    b.add_output(t_imm, p1, 1);
    b.add_input(p1, t_exp, 1);
    b.add_broadcast(p1, t_exp, p0);

    let model = b.build_model();
    assert!(model.profiles.contains(ProfileFlag::Stochastic));
    assert!(model.profiles.contains(ProfileFlag::Time));
    assert!(model.profiles.contains(ProfileFlag::ArcTime));
    assert!(model.profiles.contains(ProfileFlag::Priority));

    let (no_stoch, stoch_deg) = model.forget_stochastic();
    assert!(!no_stoch.profiles.contains(ProfileFlag::Stochastic));
    assert_eq!(no_stoch.net.transitions[t_imm.index()].kind.priority, 5);
    assert_eq!(stoch_deg.overall_kind(), ApproximationKind::OverApprox);

    let (timed_skel, skel_deg) = model.to_timed_skeleton();
    assert!(!timed_skel.profiles.contains(ProfileFlag::Stochastic));
    assert!(!timed_skel.profiles.contains(ProfileFlag::ArcTime));
    assert!(!timed_skel.profiles.contains(ProfileFlag::Priority));
    assert_eq!(skel_deg.overall_kind(), ApproximationKind::Incomplete);
    assert!(skel_deg.entries.iter().any(|e| e.detail.contains("AgeMemory")));
    assert!(skel_deg.entries.iter().any(|e| e.detail.contains("core")));
    assert!(skel_deg.entries.iter().any(|e| e.detail.contains("broadcast")));

    let (untimed, untimed_deg) = model.forget_timing();
    assert!(!untimed.profiles.contains(ProfileFlag::Time));
    assert!(!untimed.profiles.contains(ProfileFlag::ArcTime));
    assert_eq!(untimed_deg.overall_kind(), ApproximationKind::OverApprox);
    assert!(untimed.profiles.is_lpn_subset());

    let (no_prio, _) = model.forget_priorities();
    assert_eq!(no_prio.net.transitions[t_imm.index()].kind.priority, 0);
    assert_eq!(
        no_prio.net.transitions[t_imm.index()]
            .kind
            .timing
            .as_ref()
            .unwrap()
            .distribution,
        Some(Distribution::Immediate {
            weight: 1.0,
            priority: 0,
        })
    );

    let json = serde_json::to_string(&model).unwrap();
    let decoded: UniversalModel = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, model);
    assert_eq!(
        decoded.net.arcs()[0].kind.timing,
        Some(ArcTiming::age(Interval::closed(0, 2)))
    );
    assert_eq!(
        UnipnProfile::PT | ProfileFlag::Time | ProfileFlag::Stochastic,
        UnipnProfile::PT.with(ProfileFlag::Time).with(ProfileFlag::Stochastic)
    );
}

#[test]
fn invalid_distribution_records_incomplete_on_forget_stochastic() {
    let mut b = UniversalBuilder::new();
    let p = b.add_labeled_place("p", "P", 1);
    let t = b.add_timed_transition(
        "t",
        "T",
        TimingSpec::interval(Interval::closed(1, 2))
            .with_distribution(Distribution::Exponential { rate: -3.0 }),
    );
    b.add_input(p, t, 1);

    let model = b.build_model();
    let (_, step) = model.forget_stochastic();
    assert_eq!(step.overall_kind(), ApproximationKind::Incomplete);
}

#[test]
fn forget_stochastic_marks_non_enclosing_interval_incomplete() {
    let mut b = UniversalBuilder::new();
    let p = b.add_labeled_place("p", "P", 1);
    let t = b.add_timed_transition(
        "t",
        "T",
        TimingSpec::interval(Interval::closed(1, 2))
            .with_distribution(Distribution::Deterministic { delay: 5.0 }),
    );
    b.add_input(p, t, 1);
    let model = b.build_model();
    assert_eq!(model.validate(), Ok(()));
    let (_, step) = model.forget_stochastic();
    assert_eq!(step.overall_kind(), ApproximationKind::Incomplete);
}
