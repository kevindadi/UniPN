//! Composing Labeled Petri Net + Extended Arcs + Dense Time (`timed` feature).
//!
//! Profile: `Pt | ExtendedArcs | Labeled | Time`.
//! Demonstrates:
//! - Attaching dense-time `Interval`s directly to labeled transitions with
//!   `Read` and `Inhibitor` arcs — no separate timed-net wrapper type needed
//! - Verifying via DBM `state_class_graph` that timing prevents a race to `bad`
//! - Contrasting with `forget_timing()` (`OverApprox`), which admits `bad`
//! - Exporting to Tina, Romeo, and TAPAAL codecs with degradation inspection
//!
//! Run with: `cargo run --example timed_lpn`.

use unipn::analysis::tpn::{TpnSemantics, state_class_graph};
use unipn::{
    AnalysisConfig, ApproximationKind, ExternalCodec, Interval, ProfileFlag, RomeoCodec,
    TapaalCodec, TinaCodec, TimingSpec, UniversalBuilder,
};

fn main() {
    let mut b = UniversalBuilder::new();

    let ready_fast = b.add_labeled_place("ready_fast", "ReadyFast", 1);
    let ready_slow = b.add_labeled_place("ready_slow", "ReadySlow", 1);
    let safe_flag = b.add_labeled_place("safe_flag", "SafeFlag", 0);
    let done = b.add_labeled_place("done", "Done", 0);
    let bad = b.add_labeled_place("bad", "Bad", 0);

    // Fast path always fires in [1, 2], setting `safe_flag` before the slow path enables.
    let t_fast = b.add_timed_transition(
        "t_fast",
        "fast",
        TimingSpec::interval(Interval::closed(1, 2)),
    );
    b.add_input(ready_fast, t_fast, 1);
    b.add_output(t_fast, safe_flag, 1);

    // Slow timeout fires in [5, 6] only while `safe_flag` is still empty (Inhibitor).
    let t_timeout = b.add_timed_transition(
        "t_timeout",
        "timeout",
        TimingSpec::interval(Interval::closed(5, 6)),
    );
    b.add_input(ready_slow, t_timeout, 1);
    b.add_inhibitor(safe_flag, t_timeout, 1);
    b.add_output(t_timeout, bad, 1);

    // Safe completion reads `safe_flag` (Read) and finishes in [0, 1].
    let t_finish = b.add_timed_transition(
        "t_finish",
        "finish",
        TimingSpec::interval(Interval::closed(0, 1)),
    );
    b.add_input(ready_slow, t_finish, 1);
    b.add_read(safe_flag, t_finish, 1);
    b.add_output(t_finish, done, 1);

    let model = b.build_model();
    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));
    assert!(model.profiles.contains(ProfileFlag::Time));

    let (timed, skel_deg) = model.to_timed_skeleton();
    assert!(skel_deg.is_exact());
    let m0 = timed
        .initial_count_marking()
        .expect("concrete timed marking");
    let scg = state_class_graph(
        &timed.net,
        m0,
        TpnSemantics::default(),
        &AnalysisConfig::default(),
    )
    .expect("state class graph");

    let timed_reaches_bad = scg.states.iter().any(|c| c.marking.tokens(bad) > 0);
    let timed_reaches_done = scg.states.iter().any(|c| c.marking.tokens(done) > 0);
    assert!(!timed_reaches_bad);
    assert!(timed_reaches_done);

    // Forgetting timing yields an explicit OverApprox where the timeout race becomes reachable.
    let (untimed, time_deg) = model.forget_timing();
    assert_eq!(time_deg.overall_kind(), ApproximationKind::OverApprox);
    let untimed_graph = untimed.explore_lpn(&AnalysisConfig::default());
    let untimed_reaches_bad = untimed_graph.states.iter().any(|m| m.tokens(bad) > 0);
    assert!(untimed_reaches_bad);

    let (_tina, _, tina_deg) = TinaCodec.export(&model).expect("Tina export");
    let (_romeo, _, romeo_deg) = RomeoCodec.export(&model).expect("Romeo export");
    let (_tapaal, _, tapaal_deg) = TapaalCodec.export(&model).expect("TAPAAL export");
    assert!(tina_deg.is_exact());
    assert!(romeo_deg.is_exact());
    // TAPAAL models token ages on arcs rather than transition firing intervals,
    // so exporting transition-level `TimingSpec` explicitly records degradation.
    assert!(!tapaal_deg.is_exact());

    println!(
        "timed_lpn: profile={:?}, scg_classes={}, timed_bad={}, untimed_states={}, untimed_bad={}, tina={:?}, romeo={:?}, tapaal={:?}",
        model.profiles.flags(),
        scg.state_count(),
        timed_reaches_bad,
        untimed_graph.state_count(),
        untimed_reaches_bad,
        tina_deg.overall_kind(),
        romeo_deg.overall_kind(),
        tapaal_deg.overall_kind()
    );
}
