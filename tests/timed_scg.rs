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
