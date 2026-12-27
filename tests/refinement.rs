//! Integration tests for branch-pruning stuttering refinement
//! (`unipn::analysis::refinement`).

use unipn::{
    AnalysisConfig, ControlSub, PlaceRoleTag, UniversalBuilder, check_net_refinement,
    check_stuttering_refinement, explore,
};

#[test]
fn stuttering_and_branch_pruning_pass_simulation() {
    // Spec:
    //   0 --τ--> 1 --"lock(m)"--> 2 --"unlock(m)"--> 3
    //   0 --"alt"--> 4
    let spec_edges = [
        (0, 1, None),
        (1, 2, Some("lock(m)")),
        (2, 3, Some("unlock(m)")),
        (0, 4, Some("alt")),
    ];

    // Impl prunes the `"alt"` branch and adds extra silent τ steps around lock/unlock.
    let impl_edges = [
        (0, 1, None, 10),
        (1, 2, None, 11),
        (2, 3, Some("lock(m)"), 12),
        (3, 4, None, 13),
        (4, 5, Some("unlock(m)"), 14),
    ];

    let res = check_stuttering_refinement(
        6,
        0,
        &impl_edges,
        5,
        0,
        &spec_edges,
        |_| false,
        |_| false,
        |s| s == 3 || s == 4,
        false,
    );

    assert!(res.simulated);
    assert!(res.simulation_witness.is_none());
    assert!(res.deadlocked_impl_states.is_empty());
    assert!(!res.spec_has_deadlock);
    assert!(res.lock_divergences.is_empty());
}

#[test]
fn unauthorized_action_produces_shortest_distinguishing_witness() {
    // Spec: 0 --"lock(a)"--> 1 --"unlock(a)"--> 2
    let spec_edges = [(0, 1, Some("lock(a)")), (1, 2, Some("unlock(a)"))];

    // Impl: 0 --τ--> 1 --"lock(a)"--> 2 --"lock(b)"--> 3 (unauthorized!)
    let impl_edges = [
        (0, 1, None, 100),
        (1, 2, Some("lock(a)"), 101),
        (2, 3, Some("lock(b)"), 102),
    ];

    let res = check_stuttering_refinement(
        4,
        0,
        &impl_edges,
        3,
        0,
        &spec_edges,
        |_| false,
        |_| false,
        |_| false,
        false,
    );

    assert!(!res.simulated);
    let w = res.simulation_witness.expect("expected witness");
    assert_eq!(w.impl_state_path, vec![0, 1, 2, 3]);
    assert_eq!(w.impl_edge_tags, vec![100, 101, 102]);
    assert_eq!(w.observable_trace, vec!["lock(a)", "lock(b)"]);
    assert_eq!(w.failed_action, Some("lock(b)"));
}

#[test]
fn pure_branching_time_simulation_failure_is_detected() {
    // Classic trace-equivalent but non-simulated pair:
    //   Spec: 0 -a-> 1 -b-> 2,  and  0 -a-> 3 -c-> 4  (early choice)
    //   Impl: 0 -a-> 1, 1 -b-> 2, 1 -c-> 3            (late choice)
    // Every trace {a, ab, ac} of impl is a trace of spec, yet neither spec
    // state 1 nor 3 simulates impl state 1!
    let spec_edges = [
        (0, 1, Some("a")),
        (1, 2, Some("b")),
        (0, 3, Some("a")),
        (3, 4, Some("c")),
    ];
    let impl_edges = [
        (0, 1, Some("a"), 1),
        (1, 2, Some("b"), 2),
        (1, 3, Some("c"), 3),
    ];

    let res = check_stuttering_refinement(
        4,
        0,
        &impl_edges,
        5,
        0,
        &spec_edges,
        |_| false,
        |_| false,
        |_| false,
        false,
    );

    assert!(!res.simulated);
    let w = res.simulation_witness.expect("branching witness expected");
    assert!(!w.impl_edge_tags.is_empty());
    assert_eq!(w.impl_state_path.first(), Some(&0));
}

#[test]
fn deadlock_and_lock_tau_divergence_detection() {
    // Spec: 0 --"lock"--> 1 --"unlock"--> 2
    let spec_edges = [(0, 1, Some("lock")), (1, 2, Some("unlock"))];

    // Impl:
    //   0 --"lock"--> 1 --τ--> 2 --τ--> 1  (lock-holding τ-divergence!)
    //   1 --"unlock"--> 3
    //   0 --τ--> 4 (deadlocked state)
    //   5 (unreachable deadlocked state — must NOT be reported!)
    let impl_edges = [
        (0, 1, Some("lock"), 10),
        (1, 2, None, 11),
        (2, 1, None, 12),
        (1, 3, Some("unlock"), 13),
        (0, 4, None, 14),
    ];

    let res = check_stuttering_refinement(
        6,
        0,
        &impl_edges,
        3,
        0,
        &spec_edges,
        |s| s == 4 || s == 5,
        |_| false,
        |s| s == 1 || s == 2,
        false,
    );

    assert!(res.simulated);
    assert_eq!(res.deadlocked_impl_states, vec![4]);
    assert!(!res.spec_has_deadlock);
    assert_eq!(res.lock_divergences.len(), 1);
    let div = &res.lock_divergences[0];
    assert_eq!(div.prefix_states, vec![0, 1]);
    assert_eq!(div.prefix_edge_tags, vec![10]);
    assert_eq!(div.cycle_states, vec![1, 2]);
    assert_eq!(div.cycle_edge_tags, vec![11, 12]);

    // When `spec_has_lock_tau_cycle` is true, lock divergences are permitted.
    let res_allowed = check_stuttering_refinement(
        6,
        0,
        &impl_edges,
        3,
        0,
        &spec_edges,
        |s| s == 4,
        |_| false,
        |s| s == 1 || s == 2,
        true,
    );
    assert!(res_allowed.lock_divergences.is_empty());
}

#[test]
fn check_net_refinement_wrapper_on_petri_nets() {
    // Spec net: lock -> unlock
    let mut sb = UniversalBuilder::new();
    let s0 = sb.add_labeled_place("s0", "Start", 1);
    sb.net_mut().places[s0.index()].kind.role = PlaceRoleTag::Control(ControlSub::FunctionStart);
    let s1 = sb.add_labeled_place("s1", "Mid", 0);
    sb.net_mut().places[s1.index()].kind.role = PlaceRoleTag::Control(ControlSub::BasicBlock);
    let s2 = sb.add_labeled_place("s2", "End", 0);
    sb.net_mut().places[s2.index()].kind.role = PlaceRoleTag::Control(ControlSub::FunctionEnd);
    let sm = sb.add_labeled_place("m", "Lock", 1);
    sb.net_mut().places[sm.index()].kind.role = PlaceRoleTag::Resource;
    let st_lock = sb.add_labeled_transition("lock", "lock(0)");
    sb.add_input(s0, st_lock, 1);
    sb.add_input(sm, st_lock, 1);
    sb.add_output(st_lock, s1, 1);
    let st_unlock = sb.add_labeled_transition("unlock", "unlock(0)");
    sb.add_input(s1, st_unlock, 1);
    sb.add_output(st_unlock, s2, 1);
    sb.add_output(st_unlock, sm, 1);
    let spec_model = sb.build_model();
    let spec_graph = explore(
        &spec_model.net,
        spec_model.initial_count_marking().unwrap(),
        &AnalysisConfig::default(),
    );

    // Impl net: lock -> tau_work -> unlock
    let mut ib = UniversalBuilder::new();
    let i0 = ib.add_labeled_place("i0", "Start", 1);
    ib.net_mut().places[i0.index()].kind.role = PlaceRoleTag::Control(ControlSub::FunctionStart);
    let i1 = ib.add_labeled_place("i1", "Mid1", 0);
    ib.net_mut().places[i1.index()].kind.role = PlaceRoleTag::Control(ControlSub::BasicBlock);
    let i2 = ib.add_labeled_place("i2", "Mid2", 0);
    ib.net_mut().places[i2.index()].kind.role = PlaceRoleTag::Control(ControlSub::BasicBlock);
    let i3 = ib.add_labeled_place("i3", "End", 0);
    ib.net_mut().places[i3.index()].kind.role = PlaceRoleTag::Control(ControlSub::FunctionEnd);
    let im = ib.add_labeled_place("m", "Lock", 1);
    ib.net_mut().places[im.index()].kind.role = PlaceRoleTag::Resource;
    let it_lock = ib.add_labeled_transition("lock", "lock(0)");
    ib.add_input(i0, it_lock, 1);
    ib.add_input(im, it_lock, 1);
    ib.add_output(it_lock, i1, 1);
    let it_work = ib.add_labeled_transition("work", "");
    ib.add_input(i1, it_work, 1);
    ib.add_output(it_work, i2, 1);
    let it_unlock = ib.add_labeled_transition("unlock", "unlock(0)");
    ib.add_input(i2, it_unlock, 1);
    ib.add_output(it_unlock, i3, 1);
    ib.add_output(it_unlock, im, 1);
    let impl_model = ib.build_model();
    let impl_graph = explore(
        &impl_model.net,
        impl_model.initial_count_marking().unwrap(),
        &AnalysisConfig::default(),
    );

    let res = check_net_refinement(
        &impl_graph,
        &spec_graph,
        |t| impl_model.net.transition(t).and_then(|tr| tr.kind.observable_label().map(str::to_string)),
        |t| spec_model.net.transition(t).and_then(|tr| tr.kind.observable_label().map(str::to_string)),
        |m| impl_model.net.is_deadlock(m),
        |m| spec_model.net.is_deadlock(m),
        |m| m.tokens(im) == 0,
        |m| m.tokens(sm) == 0,
    );

    assert!(res.simulated);
    assert!(res.deadlocked_impl_states.is_empty());
    assert!(res.lock_divergences.is_empty());
}

#[test]
fn branching_time_back_edge_u_next_lt_u_extracts_complete_witness() {
    // Impl has a back-edge 2 -r-> 1 (u_next < u) into the late-choice state 1.
    let impl_edges = [
        (0, 1, Some("p"), 10),
        (0, 2, Some("q"), 11),
        (2, 1, Some("r"), 12),
        (1, 3, Some("b"), 13),
        (1, 4, Some("c"), 14),
    ];
    // Spec allows late choice after `p`, but forces early choice after `q -> r`.
    let spec_edges = [
        (0, 1, Some("p")),
        (1, 2, Some("b")),
        (1, 3, Some("c")),
        (0, 4, Some("q")),
        (4, 5, Some("r")),
        (5, 6, Some("b")),
        (0, 7, Some("q")),
        (7, 8, Some("r")),
        (8, 9, Some("c")),
    ];

    let res = check_stuttering_refinement(
        5,
        0,
        &impl_edges,
        10,
        0,
        &spec_edges,
        |_| false,
        |_| false,
        |_| false,
        false,
    );
    assert!(!res.simulated);
    let w = res.simulation_witness.expect("expected branching witness");
    assert_eq!(w.impl_state_path.len(), 4);
    assert_eq!(w.impl_edge_tags.len(), 3);
    assert_eq!(w.observable_trace.len(), 3);
    assert_eq!(w.observable_trace[0], "q");
    assert_eq!(w.observable_trace[1], "r");
    assert!(matches!(w.failed_action, Some("b") | Some("c")));
}
