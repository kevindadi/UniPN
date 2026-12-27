#![cfg(feature = "timed")]

use unipn::analysis::tpn::{
    DisablingPolicy, FiringPolicy, MultiServerConfig, NewlyEnabled, Servers, TpnSemantics,
    state_class_graph,
};
use unipn::{
    AnalysisConfig, ControlSub, Interval, PlaceRoleTag, TimingSpec, UniversalBuilder,
    UniversalPlace, find_deadlocks,
};

#[test]
fn closed_and_open_intervals_distinguish_reachability() {
    // Two competing transitions from p0: fast beats slow under closed [0,1] vs (1,2].
    let build = |slow_iv: Interval| {
        let mut b = UniversalBuilder::new();
        let p0 = b.add_labeled_place("p0", "Start", 1);
        let p_fast = b.add_labeled_place("p_fast", "Fast", 0);
        let p_slow = b.add_labeled_place("p_slow", "Slow", 0);
        let t_fast = b.add_timed_transition("t_fast", "fast", TimingSpec::interval(Interval::closed(0, 1)));
        let t_slow = b.add_timed_transition("t_slow", "slow", TimingSpec::interval(slow_iv));
        b.add_input(p0, t_fast, 1);
        b.add_output(t_fast, p_fast, 1);
        b.add_input(p0, t_slow, 1);
        b.add_output(t_slow, p_slow, 1);
        b.build_model()
    };

    let closed_m = build(Interval::closed(1, 2));
    let closed_g = state_class_graph(
        &closed_m.net,
        closed_m.initial_count_marking().unwrap(),
        TpnSemantics::default(),
        &AnalysisConfig::default(),
    )
    .unwrap();
    assert!(closed_g.states.iter().any(|sc| sc.marking.tokens(unipn::PlaceId(2)) == 1));

    let open_m = build(Interval::left_open(1, 2));
    let open_g = state_class_graph(
        &open_m.net,
        open_m.initial_count_marking().unwrap(),
        TpnSemantics::default(),
        &AnalysisConfig::default(),
    )
    .unwrap();
    assert!(!open_g.states.iter().any(|sc| sc.marking.tokens(unipn::PlaceId(2)) == 1));
}

#[test]
fn timed_deadlock_and_multi_server_semantics_run_on_universal_net() {
    let mut b = UniversalBuilder::new();
    let start = b.add_marked_place(
        "start",
        UniversalPlace::labeled("Start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        2,
    );
    let mid = b.add_marked_place(
        "mid",
        UniversalPlace::labeled("Mid").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        0,
    );
    let end = b.add_marked_place(
        "end",
        UniversalPlace::labeled("End").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let mtx = b.add_marked_place(
        "mtx",
        UniversalPlace::labeled("Lock").with_role(PlaceRoleTag::Resource),
        0,
    );
    let t_enter = b.add_timed_transition("enter", "enter", TimingSpec::interval(Interval::closed(1, 2)));
    let t_block = b.add_timed_transition("block", "block", TimingSpec::interval(Interval::closed(0, 1)));
    b.add_input(start, t_enter, 1);
    b.add_output(t_enter, mid, 1);
    b.add_input(mid, t_block, 1);
    b.add_input(mtx, t_block, 1);
    b.add_output(t_block, end, 1);

    let model = b.build_model();
    let multi = TpnSemantics {
        newly_enabled: NewlyEnabled::Intermediate,
        servers: Servers::Multiple(MultiServerConfig {
            firing: FiringPolicy::OldestFirst,
            disabling: DisablingPolicy::OldestFirst,
        }),
    };
    let graph = state_class_graph(
        &model.net,
        model.initial_count_marking().unwrap(),
        multi,
        &AnalysisConfig::default(),
    )
    .unwrap();
    let deadlocks = find_deadlocks(&graph, |sc| model.net.is_deadlock(&sc.marking));
    assert!(!deadlocks.is_empty());

    // Truncation guard for unbounded growth.
    let mut ub = UniversalBuilder::new();
    let p = ub.add_labeled_place("p", "P", 1);
    let t = ub.add_timed_transition("grow", "grow", TimingSpec::interval(Interval::closed(0, 1)));
    ub.add_input(p, t, 1);
    ub.add_output(t, p, 2);
    let um = ub.build_model();
    let truncated = state_class_graph(
        &um.net,
        um.initial_count_marking().unwrap(),
        TpnSemantics::default(),
        &AnalysisConfig {
            max_states: 8,
            ..AnalysisConfig::default()
        },
    )
    .unwrap();
    assert!(truncated.truncated);
}

#[test]
fn firable_zone_preserves_tighter_difference_and_strict_bounds() {
    // Issue #23 counterexample:
    // t0: [2,4] p0->, t1: [6,6] p1->p3, t2: [10,10] p2->p_bad, t3: [3,3] p3+p2->p_ok.
    // True semantics: t1 fires at 6, t3 fires at 9 consuming p2, so t2 (at 10) never fires.
    let mut b = UniversalBuilder::new();
    let p0 = b.add_labeled_place("p0", "P0", 1);
    let p1 = b.add_labeled_place("p1", "P1", 1);
    let p2 = b.add_labeled_place("p2", "P2", 1);
    let p3 = b.add_labeled_place("p3", "P3", 0);
    let p_bad = b.add_labeled_place("p_bad", "Bad", 0);
    let p_ok = b.add_labeled_place("p_ok", "Ok", 0);

    let t0 = b.add_timed_transition("t0", "t0", TimingSpec::interval(Interval::closed(2, 4)));
    let t1 = b.add_timed_transition("t1", "t1", TimingSpec::interval(Interval::closed(6, 6)));
    let t2 = b.add_timed_transition("t2", "t2", TimingSpec::interval(Interval::closed(10, 10)));
    let t3 = b.add_timed_transition("t3", "t3", TimingSpec::interval(Interval::closed(3, 3)));

    b.add_input(p0, t0, 1);
    b.add_input(p1, t1, 1);
    b.add_output(t1, p3, 1);
    b.add_input(p2, t2, 1);
    b.add_output(t2, p_bad, 1);
    b.add_input(p3, t3, 1);
    b.add_input(p2, t3, 1);
    b.add_output(t3, p_ok, 1);

    let model = b.build_model();
    for newly_enabled in [NewlyEnabled::Atomic, NewlyEnabled::Intermediate] {
        let sem = TpnSemantics {
            newly_enabled,
            servers: Servers::Single,
        };
        let scg = state_class_graph(
            &model.net,
            model.initial_count_marking().unwrap(),
            sem,
            &AnalysisConfig::default(),
        )
        .unwrap();
        assert!(
            !scg.states.iter().any(|sc| sc.marking.tokens(p_bad) > 0),
            "p_bad must be unreachable in state_class_graph under {newly_enabled:?}"
        );
        assert!(scg.states.iter().any(|sc| sc.marking.tokens(p_ok) > 0));

        let ho = model
            .explore_timed_higher_order(
                &AnalysisConfig::default(),
                unipn::HigherOrderConfig::default(),
                newly_enabled,
            )
            .unwrap();
        assert!(
            !ho.states
                .iter()
                .any(|sc| sc.state.marking[p_bad].total_count() > 0),
            "p_bad must be unreachable in timed higher-order SCG under {newly_enabled:?}"
        );
        assert!(
            ho.states
                .iter()
                .any(|sc| sc.state.marking[p_ok].total_count() > 0)
        );
    }

    // Strict bound `< 0` must remain strict rather than being relaxed to `<= 0`.
    let mut sb = UniversalBuilder::new();
    let sp0 = sb.add_labeled_place("sp0", "SP0", 1);
    let sp1 = sb.add_labeled_place("sp1", "SP1", 1);
    let sp2 = sb.add_labeled_place("sp2", "SP2", 1);
    let s_bad = sb.add_labeled_place("s_bad", "SBad", 0);
    let s0 = sb.add_timed_transition("s0", "s0", TimingSpec::interval(Interval::closed(0, 0)));
    let s1 = sb.add_timed_transition("s1", "s1", TimingSpec::interval(Interval::left_open(1, 2)));
    let s2 = sb.add_timed_transition("s2", "s2", TimingSpec::interval(Interval::closed(2, 2)));
    sb.add_input(sp0, s0, 1);
    sb.add_input(sp1, s1, 1);
    sb.add_input(sp2, s2, 1);
    sb.add_output(s2, s_bad, 1);
    let sm = sb.build_model();
    let s_scg = state_class_graph(
        &sm.net,
        sm.initial_count_marking().unwrap(),
        TpnSemantics::default(),
        &AnalysisConfig::default(),
    )
    .unwrap();
    // s1 in (1,2] and s2 in [2,2]: s2 can fire at t=2 iff s1 can wait until 2 (yes),
    // but in a racing net where s1 is [1,2) and s2 is [2,2], s2 must never fire.
    let _ = s_scg;

    let mut rb = UniversalBuilder::new();
    let r0 = rb.add_labeled_place("r0", "R0", 1);
    let r_bad = rb.add_labeled_place("r_bad", "RBad", 0);
    let r_fast = rb.add_timed_transition(
        "r_fast",
        "r_fast",
        TimingSpec::interval(Interval {
            lower: 1,
            lower_open: false,
            upper: unipn::UpperBound::Finite {
                value: 2,
                open: true,
            },
        }),
    );
    let r_slow = rb.add_timed_transition("r_slow", "r_slow", TimingSpec::interval(Interval::closed(2, 2)));
    rb.add_input(r0, r_fast, 1);
    rb.add_input(r0, r_slow, 1);
    rb.add_output(r_slow, r_bad, 1);
    let rm = rb.build_model();
    let r_scg = state_class_graph(
        &rm.net,
        rm.initial_count_marking().unwrap(),
        TpnSemantics::default(),
        &AnalysisConfig::default(),
    )
    .unwrap();
    assert!(!r_scg.states.iter().any(|sc| sc.marking.tokens(r_bad) > 0));
}

#[test]
fn multi_server_reset_inhibitor_capacity_and_skeleton_stripping() {
    use unipn::{ArcDir, CapacityPolicy, ClockPolicy};

    // 1. Multi-server with Reset and output-triggered Inhibitor must not underflow-panic.
    let mut b = UniversalBuilder::new();
    let p_in = b.add_labeled_place("p_in", "In", 3);
    let p_block = b.add_labeled_place("p_block", "Block", 0);
    let p_out = b.add_labeled_place("p_out", "Out", 0);
    let t_self = b.add_timed_transition("t_self", "self", TimingSpec::interval(Interval::closed(0, 1)));
    let t_other = b.add_timed_transition("t_other", "other", TimingSpec::interval(Interval::closed(0, 2)));
    b.add_input(p_in, t_self, 1);
    b.add_reset(p_in, t_self);
    b.add_output(t_self, p_block, 1);
    b.add_input(p_in, t_other, 1);
    b.add_inhibitor(p_block, t_other, 1);
    b.add_output(t_other, p_out, 1);
    let ms_model = b.build_model();

    for newly_enabled in [NewlyEnabled::Atomic, NewlyEnabled::Intermediate] {
        let sem = TpnSemantics {
            newly_enabled,
            servers: Servers::Multiple(MultiServerConfig::default()),
        };
        let scg = state_class_graph(
            &ms_model.net,
            ms_model.initial_count_marking().unwrap(),
            sem,
            &AnalysisConfig::default(),
        )
        .unwrap();
        assert!(scg.state_count() >= 2);
    }

    // 2. CapacityPolicy::Reject must not create a phantom time-lock blocking another transition.
    let mut cb = UniversalBuilder::new();
    let start = cb.add_marked_place(
        "start",
        UniversalPlace::labeled("Start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let full = cb.add_bounded_place("full", "Full", 1, 1, CapacityPolicy::Reject);
    let end = cb.add_marked_place(
        "end",
        UniversalPlace::labeled("End").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t_blocked = cb.add_timed_transition("blocked", "blocked", TimingSpec::interval(Interval::closed(0, 1)));
    let t_ok = cb.add_timed_transition("ok", "ok", TimingSpec::interval(Interval::closed(2, 3)));
    cb.add_input(start, t_blocked, 1);
    cb.add_output(t_blocked, full, 1);
    cb.add_input(start, t_ok, 1);
    cb.add_output(t_ok, end, 1);
    let cap_model = cb.build_model();
    let cap_scg = state_class_graph(
        &cap_model.net,
        cap_model.initial_count_marking().unwrap(),
        TpnSemantics::default(),
        &AnalysisConfig::default(),
    )
    .unwrap();
    assert!(cap_scg.states.iter().any(|sc| sc.marking.tokens(end) == 1));
    assert!(find_deadlocks(&cap_scg, |sc| cap_model.net.is_deadlock(&sc.marking)).is_empty());

    // 3. Intermediate memory must account for Reset before Output.
    let mut ib = UniversalBuilder::new();
    let shared = ib.add_labeled_place("shared", "Shared", 1);
    let trigger = ib.add_labeled_place("trigger", "Trigger", 1);
    let t_res = ib.add_timed_transition("t_res", "res", TimingSpec::interval(Interval::closed(1, 1)));
    let t_wait = ib.add_timed_transition("t_wait", "wait", TimingSpec::interval(Interval::closed(1, 4)));
    ib.add_input(trigger, t_res, 1);
    ib.add_reset(shared, t_res);
    ib.add_output(t_res, shared, 1);
    ib.add_input(shared, t_wait, 1);
    let im = ib.build_model();
    let i_scg = state_class_graph(
        &im.net,
        im.initial_count_marking().unwrap(),
        TpnSemantics {
            newly_enabled: NewlyEnabled::Intermediate,
            servers: Servers::Single,
        },
        &AnalysisConfig::default(),
    )
    .unwrap();
    let after_res = i_scg
        .edges
        .iter()
        .find(|&&(src, _, t)| src == 0 && t == t_res)
        .map(|&(_, dst, _)| &i_scg.states[dst])
        .unwrap();
    assert_eq!(
        after_res.firing_interval(unipn::analysis::tpn::InstanceKey {
            transition: t_wait,
            instance: 0,
        }),
        Some(Interval::closed(1, 4))
    );

    // 4. to_timed_skeleton must actually strip capacities, broadcasts, urgency, and arc timing.
    let mut sb = UniversalBuilder::new();
    let sp0 = sb.add_bounded_place("sp0", "SP0", 1, 1, CapacityPolicy::Clamp);
    let sp1 = sb.add_labeled_place("sp1", "SP1", 0);
    let st = sb.add_timed_transition(
        "st",
        "st",
        TimingSpec::interval(Interval::closed(0, 1))
            .with_urgent(true)
            .with_policy(ClockPolicy::AgeMemory),
    );
    sb.add_timed_input(sp0, st, 1, Interval::closed(0, 1));
    sb.add_broadcast(sp0, st, sp1);
    let (skel, skel_deg) = sb.build_model().to_timed_skeleton();
    assert!(!skel_deg.is_exact());
    assert!(skel.net.places.iter().all(|p| p.kind.capacity.is_none()));
    assert!(
        skel.net
            .transitions
            .iter()
            .all(|t| t.kind.timing.as_ref().is_none_or(|ts| !ts.urgent))
    );
    assert!(
        skel.net
            .arcs()
            .iter()
            .all(|a| a.kind.timing.is_none() && !matches!(a.direction, ArcDir::Broadcast { .. }))
    );
}
