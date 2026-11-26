//! Integration tests for branch-pruning stuttering refinement
//! (`unipn::analysis::refinement`).

use unipn::ControlSub;
use unipn::analysis::refinement::{check_net_refinement, check_stuttering_refinement};
use unipn::analysis::{AnalysisConfig, explore};
use unipn::pt::{PtBuilder, PtPlaceKind, PtTransitionKind, TransitionType};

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
    let mut sb = PtBuilder::new();
    let s0 = sb.add_marked_place("s0", PtPlaceKind::control(ControlSub::FunctionStart), 1);
    let s1 = sb.add_place("s1", PtPlaceKind::control(ControlSub::BasicBlock));
    let s2 = sb.add_place("s2", PtPlaceKind::control(ControlSub::FunctionEnd));
    let sm = sb.add_marked_place("m", PtPlaceKind::resource(), 1);
    let st_lock = sb.add_transition("lock", PtTransitionKind::new(TransitionType::Lock(0)));
    sb.add_input_arc(s0, st_lock, 1);
    sb.add_input_arc(sm, st_lock, 1);
    sb.add_output_arc(s1, st_lock, 1);
    let st_unlock = sb.add_transition("unlock", PtTransitionKind::new(TransitionType::Unlock(0)));
    sb.add_input_arc(s1, st_unlock, 1);
    sb.add_output_arc(s2, st_unlock, 1);
    sb.add_output_arc(sm, st_unlock, 1);
    let (spec_net, spec_init) = sb.build();
    let spec_graph = explore(&spec_net, spec_init, &AnalysisConfig::default());

    // Impl net: lock -> tau_work -> unlock
    let mut ib = PtBuilder::new();
    let i0 = ib.add_marked_place("i0", PtPlaceKind::control(ControlSub::FunctionStart), 1);
    let i1 = ib.add_place("i1", PtPlaceKind::control(ControlSub::BasicBlock));
    let i2 = ib.add_place("i2", PtPlaceKind::control(ControlSub::BasicBlock));
    let i3 = ib.add_place("i3", PtPlaceKind::control(ControlSub::FunctionEnd));
    let im = ib.add_marked_place("m", PtPlaceKind::resource(), 1);
    let it_lock = ib.add_transition("lock", PtTransitionKind::new(TransitionType::Lock(0)));
    ib.add_input_arc(i0, it_lock, 1);
    ib.add_input_arc(im, it_lock, 1);
    ib.add_output_arc(i1, it_lock, 1);
    let it_work = ib.add_transition("work", PtTransitionKind::new(TransitionType::Goto));
    ib.add_input_arc(i1, it_work, 1);
    ib.add_output_arc(i2, it_work, 1);
    let it_unlock = ib.add_transition("unlock", PtTransitionKind::new(TransitionType::Unlock(0)));
    ib.add_input_arc(i2, it_unlock, 1);
    ib.add_output_arc(i3, it_unlock, 1);
    ib.add_output_arc(im, it_unlock, 1);
    let (impl_net, impl_init) = ib.build();
    let impl_graph = explore(&impl_net, impl_init, &AnalysisConfig::default());

    let res = check_net_refinement(
        &impl_graph,
        &spec_graph,
        |t| match impl_net.transition(t).unwrap().kind.transition_type {
            TransitionType::Lock(id) => Some(format!("lock({id})")),
            TransitionType::Unlock(id) => Some(format!("unlock({id})")),
            _ => None,
        },
        |t| match spec_net.transition(t).unwrap().kind.transition_type {
            TransitionType::Lock(id) => Some(format!("lock({id})")),
            TransitionType::Unlock(id) => Some(format!("unlock({id})")),
            _ => None,
        },
        |m| impl_net.is_deadlock(m),
        |m| spec_net.is_deadlock(m),
        |m| m.tokens(im) == 0,
        |m| m.tokens(sm) == 0,
    );

    assert!(res.simulated);
    assert!(res.deadlocked_impl_states.is_empty());
    assert!(res.lock_divergences.is_empty());
}
