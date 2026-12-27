//! Generalized Timed and Stochastic Petri Net (GTSPN / STPN).
//!
//! Profile: `Pt | Labeled | Priority | Time | ArcTime | Stochastic`.
//! Demonstrates:
//! - Declaring `Immediate`, `Deterministic`, `Exponential`, `Uniform`, and `Erlang`
//!   firing delay distributions plus `ClockPolicy::AgeMemory` and `ArcTiming::age`
//! - Inspecting each distribution's interval `support_enclosure()`
//! - Lossless round-tripping through `OrisCodec`
//! - Explicit forgetful chain: `forget_stochastic()` -> `to_timed_skeleton()` -> `forget_timing()`
//!
//! Run with: `cargo run --example gtspn_stochastic`.

use unipn::{
    ApproximationKind, ClockPolicy, Distribution, ExternalCodec, Interval, OrisCodec, ProfileFlag,
    TimingSpec, UniversalBuilder,
};

fn main() {
    for dist in [
        Distribution::Immediate {
            weight: 2.0,
            priority: 5,
        },
        Distribution::Deterministic { delay: 3.0 },
        Distribution::Exponential { rate: 1.5 },
        Distribution::Uniform { lo: 1.0, hi: 4.0 },
        Distribution::Erlang {
            stages: 3,
            rate: 0.75,
        },
    ] {
        let (enclosure, approx) = dist.support_enclosure().expect("valid distribution");
        println!("  dist={dist:?} -> support={enclosure:?} ({approx:?})");
    }

    let mut b = UniversalBuilder::new();
    let arrived = b.add_labeled_place("arrived", "Arrived", 1);
    let queued = b.add_labeled_place("queued", "Queued", 0);
    let served = b.add_labeled_place("served", "Served", 0);

    let dispatch = b
        .add_stochastic_transition(
            "dispatch",
            "dispatch",
            Distribution::Immediate {
                weight: 1.0,
                priority: 5,
            },
        )
        .expect("valid immediate distribution");

    let serve = b.add_timed_transition(
        "serve",
        "serve",
        TimingSpec::interval(Interval::closed(1, 4))
            .with_distribution(Distribution::Uniform { lo: 1.0, hi: 4.0 })
            .with_policy(ClockPolicy::AgeMemory),
    );

    b.add_timed_input(arrived, dispatch, 1, Interval::closed(0, 2));
    b.add_output(dispatch, queued, 1);
    b.add_input(queued, serve, 1);
    b.add_output(serve, served, 1);

    let model = b.build_model();
    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Stochastic));
    assert!(model.profiles.contains(ProfileFlag::Time));
    assert!(model.profiles.contains(ProfileFlag::ArcTime));
    assert!(model.profiles.contains(ProfileFlag::Priority));

    // Round-trip via ORIS STPN XML codec.
    let (oris_xml, _, oris_exp_deg) = OrisCodec.export(&model).expect("ORIS export");
    let (round, _, oris_imp_deg) = OrisCodec.import(&oris_xml).expect("ORIS import");
    assert_eq!(round.validate(), Ok(()));
    assert_eq!(round.net.transitions.len(), model.net.transitions.len());

    // Stepwise explicit forgetful projections.
    let (no_stoch, stoch_deg) = model.forget_stochastic();
    assert!(!no_stoch.profiles.contains(ProfileFlag::Stochastic));
    assert_eq!(stoch_deg.overall_kind(), ApproximationKind::OverApprox);

    let (skel, skel_deg) = model.to_timed_skeleton();
    assert!(!skel.profiles.contains(ProfileFlag::ArcTime));
    assert!(!skel.profiles.contains(ProfileFlag::Priority));
    assert!(!skel_deg.is_exact());

    let (untimed, time_deg) = model.forget_timing();
    assert!(untimed.profiles.is_lpn_subset());
    assert_eq!(time_deg.overall_kind(), ApproximationKind::OverApprox);

    #[cfg(feature = "timed")]
    {
        let m0 = skel
            .initial_count_marking()
            .expect("concrete skeleton marking");
        let scg = unipn::analysis::tpn::state_class_graph(
            &skel.net,
            m0,
            Default::default(),
            &Default::default(),
        )
        .expect("state class graph");
        println!("  timed_skeleton scg_classes={}", scg.state_count());
    }

    println!(
        "gtspn_stochastic: profile={:?}, oris_exp={:?}, oris_imp={:?}, forget_stoch={:?}, skel={:?}, forget_time={:?}",
        model.profiles.flags(),
        oris_exp_deg.overall_kind(),
        oris_imp_deg.overall_kind(),
        stoch_deg.overall_kind(),
        skel_deg.overall_kind(),
        time_deg.overall_kind()
    );
}
