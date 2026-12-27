use std::collections::{BTreeSet, VecDeque};

use unipn::analysis::invariants::{FarkasLimits, p_semiflows};
use unipn::net::ArcDir;
use unipn::{
    AnalysisConfig, ApproximationKind, CapacityPolicy, ControlSub, CtlFormula, DegradationReport,
    LabeledBuilder, LabeledNet, Marking, Net, NetLike, PlaceClass, PlaceRole, PlaceRoleTag,
    PlaceType, ProfileFlag, PtBuilder, PtNet, PtPlaceKind, PtTransitionKind, Semantics, Tag,
    TransitionRole, TransitionType, UnipnProfile, UniversalBuilder, UniversalModel, UniversalNet,
    UniversalPlace, check_ctl, check_stuttering_refinement, explore, find_deadlocks,
};

fn manual_plain_pt_reachable(
    net: &Net<(), (), ()>,
    initial: &Marking,
) -> (BTreeSet<Vec<usize>>, usize) {
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    let mut edge_count = 0usize;
    visited.insert(initial.0.clone());
    queue.push_back(initial.clone());

    while let Some(state) = queue.pop_front() {
        for t in net.transition_ids() {
            if !net.structurally_enabled(&state, t) {
                continue;
            }
            let mut next = state.clone();
            net.consume_inputs(&mut next, t);
            let Some(()) = net.produce_outputs_bounded(&mut next, t) else {
                continue;
            };
            net.apply_resets(&mut next, t);
            edge_count += 1;
            if visited.insert(next.0.clone()) {
                queue.push_back(next);
            }
        }
    }

    (visited, edge_count)
}

#[test]
fn plain_pt_lift_matches_structural_semantics() {
    let mut net: Net<(), (), ()> = Net::new();
    let p_in = net.add_place("in", ());
    let p_guard = net.add_place("guard", ());
    let p_block = net.add_place("block", ());
    let p_acc = net.add_place("acc", ());
    let p_out = net.add_place("out", ());

    let t_step = net.add_transition("step", ());
    let t_clear = net.add_transition("clear", ());

    net.add_arc(p_in, t_step, ArcDir::Input, 2, ());
    net.add_arc(p_guard, t_step, ArcDir::Read, 1, ());
    net.add_arc(p_block, t_step, ArcDir::Inhibitor, 1, ());
    net.add_arc(p_out, t_step, ArcDir::Output, 1, ());
    net.add_arc(p_acc, t_step, ArcDir::Reset, 1, ());

    net.add_arc(p_out, t_clear, ArcDir::Input, 1, ());
    net.add_arc(p_in, t_clear, ArcDir::Output, 2, ());

    let initial = Marking::new(vec![4, 1, 0, 3, 0]);
    let model = UniversalModel::from_plain_pt(&net, initial.clone());

    assert!(model.profiles.contains(ProfileFlag::Pt));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));
    assert!(!model.profiles.contains(ProfileFlag::Labeled));
    assert!(!model.profiles.contains(ProfileFlag::Priority));
    assert!(model.degradations.is_exact());

    let (ref_states, ref_edges) = manual_plain_pt_reachable(&net, &initial);
    let graph = explore(&model.net, model.initial.clone(), &AnalysisConfig::default());
    let univ_states: BTreeSet<Vec<usize>> = graph.states.iter().map(|m| m.0.clone()).collect();

    assert_eq!(univ_states, ref_states);
    assert_eq!(graph.edge_count(), ref_edges);
    assert!(!graph.truncated);
}

#[test]
fn labeled_net_round_trip_is_exact() {
    let mut builder: LabeledBuilder<String, String> = LabeledBuilder::new();
    let p0 = builder.add_marked_place("p0", Tag("Ready".to_string()), 1);
    let p1 = builder.add_place("p1", Tag("Running".to_string()));
    let p2 = builder.add_place("p2", Tag("Done".to_string()));
    let t0 = builder.add_transition("t0", Tag("start".to_string()));
    let t1 = builder.add_transition("t1", Tag("finish".to_string()));
    builder.add_input_arc(p0, t0, 1);
    builder.add_output_arc(p1, t0, 1);
    builder.add_input_arc(p1, t1, 1);
    builder.add_output_arc(p2, t1, 1);
    builder.add_arc(p0, t1, ArcDir::Read, 1, ());

    let (orig, init) = builder.build();
    let model = UniversalModel::from_labeled(&orig, init.clone());
    assert!(model.profiles.contains(ProfileFlag::Pt));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));
    assert!(model.degradations.is_exact());

    let (round_tripped, rt_init, report): (LabeledNet<String, String>, Marking, DegradationReport) =
        model.to_labeled_net();
    assert!(report.is_exact());
    assert_eq!(round_tripped, orig);
    assert_eq!(rt_init, init);
}

#[test]
fn pt_net_lift_preserves_roles_exploration_invariants_and_checks() {
    let mut builder = PtBuilder::new();
    let start = builder.add_marked_place(
        "fn_start",
        PtPlaceKind::control(ControlSub::FunctionStart),
        1,
    );
    let mid = builder.add_place("bb_wait", PtPlaceKind::control(ControlSub::BasicBlock));
    let end = builder.add_place("fn_end", PtPlaceKind::control(ControlSub::FunctionEnd));
    let mut lock_kind = PtPlaceKind::new(PlaceType::RESOURCE);
    lock_kind.capacity = Some(1);
    lock_kind.span = "src/lib.rs:42".to_string();
    let lock = builder.add_marked_place("mutex", lock_kind, 1);
    let flag = builder.add_place("flag", PtPlaceKind::new(PlaceClass::Resource(())));
    let inbox = builder.add_place("inbox", PtPlaceKind::new(PlaceClass::Resource(())));
    let drain = builder.add_place("drain", PtPlaceKind::new(PlaceClass::Resource(())));

    let t_lock = builder.add_transition("acquire", PtTransitionKind::new(TransitionType::Lock(1)));
    let t_wait = builder.add_transition("wait", PtTransitionKind::new(TransitionType::Wait));
    let t_unlock =
        builder.add_transition("release", PtTransitionKind::new(TransitionType::Unlock(1)));
    let t_spawn = builder.add_transition(
        "spawn",
        PtTransitionKind::new(TransitionType::Spawn("worker".to_string())),
    );

    builder.add_arc(start, t_lock, ArcDir::Input, 1, ());
    builder.add_arc(lock, t_lock, ArcDir::Input, 1, ());
    builder.add_arc(mid, t_lock, ArcDir::Output, 1, ());

    builder.add_arc(mid, t_wait, ArcDir::Input, 1, ());
    builder.add_arc(flag, t_wait, ArcDir::Inhibitor, 1, ());
    builder.add_arc(inbox, t_wait, ArcDir::Broadcast { to: drain }, 1, ());
    builder.add_arc(end, t_wait, ArcDir::Output, 1, ());
    builder.add_arc(lock, t_wait, ArcDir::Output, 1, ());

    builder.add_arc(mid, t_unlock, ArcDir::Input, 1, ());
    builder.add_arc(lock, t_unlock, ArcDir::Output, 1, ());
    builder.add_arc(end, t_unlock, ArcDir::Output, 1, ());

    builder.add_arc(end, t_spawn, ArcDir::Input, 1, ());
    builder.add_arc(start, t_spawn, ArcDir::Output, 1, ());

    let (pt_net, init): (PtNet, Marking) = builder.build();
    let model = UniversalModel::from_pt(&pt_net, init.clone());
    assert!(model.degradations.is_exact());
    assert!(model.profiles.contains(ProfileFlag::Pt));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));

    for p in pt_net.place_ids() {
        assert_eq!(model.net.is_resource(p), pt_net.is_resource(p));
        assert_eq!(model.net.is_terminal(p), pt_net.is_terminal(p));
        assert_eq!(model.net.is_wait_point(p), pt_net.is_wait_point(p));
        assert_eq!(model.net.blocked_places(&init), pt_net.blocked_places(&init));
        assert_eq!(model.net.is_deadlock(&init), pt_net.is_deadlock(&init));
        assert_eq!(
            model.net.place(p).unwrap().kind.is_terminal(),
            pt_net.place(p).unwrap().kind.is_terminal()
        );
    }
    assert_eq!(model.net.place(lock).unwrap().kind.span, "src/lib.rs:42");
    assert_eq!(
        model.net.place(lock).unwrap().kind.capacity_policy,
        CapacityPolicy::Clamp
    );

    for t in pt_net.transition_ids() {
        let u_kind = &model.net.transition(t).unwrap().kind;
        let p_kind = &pt_net.transition(t).unwrap().kind;
        assert_eq!(u_kind.is_acquire(), p_kind.is_acquire());
        assert_eq!(u_kind.is_release(), p_kind.is_release());
        assert_eq!(u_kind.is_thread_spawn(), p_kind.is_thread_spawn());
        assert_eq!(u_kind.is_thread_join(), p_kind.is_thread_join());
        assert_eq!(u_kind.is_atomic(), p_kind.is_atomic());
        assert_eq!(u_kind.is_unsafe_access(), p_kind.is_unsafe_access());
        assert_eq!(u_kind.is_blocking_wait(), p_kind.is_blocking_wait());
    }

    let cfg = AnalysisConfig::default();
    let pt_graph = explore(&pt_net, init.clone(), &cfg);
    let u_graph = explore(&model.net, model.initial.clone(), &cfg);
    assert_eq!(u_graph.state_count(), pt_graph.state_count());
    assert_eq!(u_graph.edge_count(), pt_graph.edge_count());
    assert_eq!(
        find_deadlocks(&u_graph, |m| model.net.is_deadlock(m)),
        find_deadlocks(&pt_graph, |m| pt_net.is_deadlock(m))
    );

    let pt_flows = p_semiflows(&pt_net, FarkasLimits::default()).unwrap();
    let u_flows = p_semiflows(&model.net, FarkasLimits::default()).unwrap();
    assert_eq!(u_flows, pt_flows);

    let ctl = CtlFormula::Ag {
        arg: Box::new(CtlFormula::Atom { atom: "lock_le_1" }),
    };
    let ctl_res = check_ctl(&u_graph, &ctl, |m, _| m.tokens(lock) <= 1, |a| a.to_string());
    assert!(ctl_res.satisfied);

    let edges: Vec<(usize, usize, Option<String>, usize)> = u_graph
        .edges
        .iter()
        .map(|&(s, d, t)| {
            let lbl = model.net.transition(t).unwrap().kind.observable_label();
            (s, d, lbl.map(str::to_string), t.index())
        })
        .collect();
    let spec_edges: Vec<(usize, usize, Option<String>)> =
        edges.iter().map(|(s, d, l, _)| (*s, *d, l.clone())).collect();
    let sim = check_stuttering_refinement(
        u_graph.state_count(),
        u_graph.initial,
        &edges,
        u_graph.state_count(),
        u_graph.initial,
        &spec_edges,
        |s| model.net.is_deadlock(&u_graph.states[s]),
        |s| model.net.is_deadlock(&u_graph.states[s]),
        |s| u_graph.states[s].tokens(lock) == 0,
        false,
    );
    assert!(sim.simulated);
}

#[test]
fn capacity_policies_handle_output_and_broadcast_arcs() {
    let mut b_clamp = UniversalBuilder::new();
    let src = b_clamp.add_labeled_place("src", "Src", 2);
    let dst_clamp = b_clamp.add_bounded_place("dst", "Dst", 1, 2, CapacityPolicy::Clamp);
    let bcast_src = b_clamp.add_labeled_place("bsrc", "BSrc", 3);
    let bcast_dst = b_clamp.add_bounded_place("bdst", "BDst", 0, 2, CapacityPolicy::Clamp);
    let t_clamp = b_clamp.add_labeled_transition("t", "fire");
    b_clamp.add_input(src, t_clamp, 1);
    b_clamp.add_output(t_clamp, dst_clamp, 2);
    b_clamp.add_broadcast(bcast_src, t_clamp, bcast_dst);
    let clamp_model = b_clamp.build_model();

    let clamp_graph = clamp_model.explore_lpn(&AnalysisConfig::default());
    assert_eq!(clamp_graph.state_count(), 3);
    assert_eq!(clamp_graph.states[1].tokens(src), 1);
    assert_eq!(clamp_graph.states[1].tokens(dst_clamp), 2);
    assert_eq!(clamp_graph.states[1].tokens(bcast_src), 0);
    assert_eq!(clamp_graph.states[1].tokens(bcast_dst), 2);
    assert_eq!(clamp_graph.states[2].tokens(src), 0);
    assert_eq!(clamp_graph.states[2].tokens(dst_clamp), 2);
    assert_eq!(clamp_graph.states[2].tokens(bcast_src), 0);
    assert_eq!(clamp_graph.states[2].tokens(bcast_dst), 2);

    let mut b_reject_out = UniversalBuilder::new();
    let src = b_reject_out.add_labeled_place("src", "Src", 1);
    let dst_reject = b_reject_out.add_bounded_place("dst", "Dst", 1, 1, CapacityPolicy::Reject);
    let t_out = b_reject_out.add_labeled_transition("t", "fire");
    b_reject_out.add_input(src, t_out, 1);
    b_reject_out.add_output(t_out, dst_reject, 1);
    let reject_out_model = b_reject_out.build_model();

    let out_graph = reject_out_model.explore_lpn(&AnalysisConfig::default());
    assert_eq!(out_graph.state_count(), 1);
    assert_eq!(out_graph.edge_count(), 0);

    let mut b_reject_bcast = UniversalBuilder::new();
    let src = b_reject_bcast.add_labeled_place("src", "Src", 1);
    let bsrc = b_reject_bcast.add_labeled_place("bsrc", "BSrc", 2);
    let bdst = b_reject_bcast.add_bounded_place("bdst", "BDst", 0, 1, CapacityPolicy::Reject);
    let t_bcast = b_reject_bcast.add_labeled_transition("t", "fire");
    b_reject_bcast.add_input(src, t_bcast, 1);
    b_reject_bcast.add_broadcast(bsrc, t_bcast, bdst);
    let reject_bcast_model = b_reject_bcast.build_model();

    let bcast_graph = reject_bcast_model.explore_lpn(&AnalysisConfig::default());
    assert_eq!(bcast_graph.state_count(), 1);
    assert_eq!(bcast_graph.edge_count(), 0);
}

#[test]
fn priority_view_preempts_and_forget_priorities_over_approximates() {
    let mut builder = UniversalBuilder::new();
    let start = builder.add_labeled_place("start", "Start", 1);
    let hi_done = builder.add_labeled_place("hi_done", "HiDone", 0);
    let lo_done = builder.add_labeled_place("lo_done", "LoDone", 0);
    let t_hi = builder.add_priority_transition("hi", "hi", 10);
    let t_lo = builder.add_priority_transition("lo", "lo", 0);
    builder.add_input(start, t_hi, 1);
    builder.add_output(t_hi, hi_done, 1);
    builder.add_input(start, t_lo, 1);
    builder.add_output(t_lo, lo_done, 1);

    let model = builder.build_model();
    assert!(model.profiles.has_priority());

    let prio_graph = model.explore_lpn(&AnalysisConfig::default());
    assert_eq!(prio_graph.state_count(), 2);
    assert_eq!(prio_graph.edge_count(), 1);
    assert_eq!(prio_graph.states[1].tokens(hi_done), 1);
    assert_eq!(prio_graph.states[1].tokens(lo_done), 0);

    let (relaxed, report) = model.forget_priorities();
    assert!(!relaxed.profiles.has_priority());
    assert_eq!(report.overall_kind(), ApproximationKind::OverApprox);
    assert_eq!(report.entries.len(), 1);
    assert_eq!(report.entries[0].dropped_profile, Some(ProfileFlag::Priority));

    let relaxed_graph = relaxed.explore_lpn(&AnalysisConfig::default());
    assert_eq!(relaxed_graph.state_count(), 3);
    assert_eq!(relaxed_graph.edge_count(), 2);
}

#[test]
fn degradation_lattice_and_forgetful_functors_are_explicit() {
    assert_eq!(
        ApproximationKind::Exact.combine(ApproximationKind::Extension),
        ApproximationKind::Extension
    );
    assert_eq!(
        ApproximationKind::Extension.combine(ApproximationKind::OverApprox),
        ApproximationKind::OverApprox
    );
    assert_eq!(
        ApproximationKind::Extension.combine(ApproximationKind::UnderApprox),
        ApproximationKind::UnderApprox
    );
    assert_eq!(
        ApproximationKind::OverApprox.combine(ApproximationKind::OverApprox),
        ApproximationKind::OverApprox
    );
    assert_eq!(
        ApproximationKind::UnderApprox.combine(ApproximationKind::UnderApprox),
        ApproximationKind::UnderApprox
    );
    assert_eq!(
        ApproximationKind::OverApprox.combine(ApproximationKind::UnderApprox),
        ApproximationKind::Incomplete
    );
    assert_eq!(
        ApproximationKind::Incomplete.combine(ApproximationKind::Exact),
        ApproximationKind::Incomplete
    );

    let mut builder = UniversalBuilder::new();
    let p = builder.add_labeled_place("p", "P", 1);
    let q = builder.add_labeled_place("q", "Q", 0);
    let t = builder.add_labeled_transition("t", "go");
    builder.add_input(p, t, 1);
    builder.add_output(t, q, 1);
    let mut model = builder.build_model();
    model.profiles |= ProfileFlag::Time | ProfileFlag::Stochastic | ProfileFlag::Data;
    assert!(!model.profiles.is_lpn_subset());

    let (lpn, step_report) = model.forget_to_lpn();
    assert!(lpn.profiles.is_lpn_subset());
    assert_eq!(step_report.entries.len(), 3);
    assert_eq!(step_report.overall_kind(), ApproximationKind::OverApprox);
    assert_eq!(lpn.degradations, step_report);

    let mut b_reject = UniversalBuilder::new();
    let r = b_reject.add_bounded_place("r", "R", 0, 2, CapacityPolicy::Reject);
    let tr = b_reject.add_labeled_transition("tr", "put");
    b_reject.add_output(tr, r, 1);
    let (_, _, reject_report) = b_reject.build_model().to_labeled_net();
    assert_eq!(reject_report.overall_kind(), ApproximationKind::OverApprox);

    let mut b_clamp = UniversalBuilder::new();
    let c = b_clamp.add_bounded_place("c", "C", 0, 2, CapacityPolicy::Clamp);
    let tc = b_clamp.add_labeled_transition("tc", "put");
    b_clamp.add_output(tc, c, 1);
    let (_, _, clamp_report) = b_clamp.build_model().to_labeled_net();
    assert_eq!(clamp_report.overall_kind(), ApproximationKind::Incomplete);

    let mut b_bcast = UniversalBuilder::new();
    let bs = b_bcast.add_labeled_place("bs", "BS", 1);
    let bd = b_bcast.add_labeled_place("bd", "BD", 0);
    let tb = b_bcast.add_labeled_transition("tb", "move");
    b_bcast.add_broadcast(bs, tb, bd);
    let (_, _, bcast_report) = b_bcast.build_model().to_labeled_net();
    assert_eq!(bcast_report.overall_kind(), ApproximationKind::Incomplete);
}

#[test]
fn universal_model_serde_json_round_trip() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_bounded_place("p0", "Ready", 1, 2, CapacityPolicy::Clamp);
    let p1 = builder.add_labeled_place("p1", "Done", 0);
    let t0 = builder.add_priority_transition("t0", "step", 5);
    builder.add_input(p0, t0, 1);
    builder.add_output(t0, p1, 1);
    builder.add_reset(p0, t0);

    let mut model = builder.build_model();
    model.degradations.record(
        "test_pass",
        Some(ProfileFlag::Time),
        ApproximationKind::OverApprox,
        "dropped sample timing annotation",
    );
    model.profiles = UnipnProfile::LPN | ProfileFlag::ExtendedArcs | ProfileFlag::Priority;

    let json = serde_json::to_string_pretty(&model).unwrap();
    assert!(json.contains("\"Pt\""));
    assert!(json.contains("\"Labeled\""));
    assert!(json.contains("\"ExtendedArcs\""));
    assert!(json.contains("\"Priority\""));

    let decoded: UniversalModel = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, model);
}

#[test]
fn reject_capacity_deadlock_and_self_loop_boundary() {
    // Control place feeding a full Reject-policy destination must be blocked and deadlocked.
    let mut b_dead = UniversalBuilder::new();
    let ctrl = b_dead.add_marked_place(
        "ctrl",
        UniversalPlace::labeled("BB").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let full = b_dead.add_bounded_place("full", "Full", 1, 1, CapacityPolicy::Reject);
    let t_dead = b_dead.add_labeled_transition("t_dead", "enter");
    b_dead.add_input(ctrl, t_dead, 1);
    b_dead.add_output(t_dead, full, 1);
    let dead_model = b_dead.build_model();

    assert!(!dead_model.net.can_fire(&dead_model.initial, t_dead));
    let dead_graph = dead_model.explore_lpn(&AnalysisConfig::default());
    assert_eq!(dead_graph.blocked, vec![0]);
    assert_eq!(
        find_deadlocks(&dead_graph, |m| dead_model.net.is_deadlock(m)),
        vec![0]
    );

    // Self-loop on a full Reject-policy place must remain enabled and preserve the marking.
    let mut b_loop = UniversalBuilder::new();
    let res = b_loop.add_bounded_place("res", "Res", 1, 1, CapacityPolicy::Reject);
    let t_loop = b_loop.add_labeled_transition("t_loop", "use");
    b_loop.add_input(res, t_loop, 1);
    b_loop.add_output(t_loop, res, 1);
    let loop_model = b_loop.build_model();

    assert!(loop_model.net.can_fire(&loop_model.initial, t_loop));
    assert_eq!(
        NetLike::fire(&loop_model.net, &loop_model.initial, t_loop),
        Some(loop_model.initial.clone())
    );

    // Mixed Clamp output -> Broadcast -> Reject destination chain.
    let build_chain = |dst_cap: usize| {
        let mut b = UniversalBuilder::new();
        let src = b.add_bounded_place("src", "Src", 1, 2, CapacityPolicy::Clamp);
        let dst = b.add_bounded_place("dst", "Dst", 0, dst_cap, CapacityPolicy::Reject);
        let t = b.add_labeled_transition("t", "flush");
        b.add_output(t, src, 5);
        b.add_broadcast(src, t, dst);
        (b.build_model(), dst, t)
    };

    let (too_small, _, t_small) = build_chain(1);
    assert!(!too_small.net.can_fire(&too_small.initial, t_small));
    assert_eq!(
        NetLike::fire(&too_small.net, &too_small.initial, t_small),
        None
    );

    let (just_right, dst_ok, t_ok) = build_chain(2);
    assert!(just_right.net.can_fire(&just_right.initial, t_ok));
    let next = NetLike::fire(&just_right.net, &just_right.initial, t_ok).unwrap();
    assert_eq!(next.tokens(dst_ok), 2);
}

#[test]
fn capacity_blocked_high_priority_does_not_preempt_fireable_low_priority() {
    let mut builder = UniversalBuilder::new();
    let start = builder.add_labeled_place("start", "Start", 1);
    let full = builder.add_bounded_place("full", "Full", 1, 1, CapacityPolicy::Reject);
    let lo_done = builder.add_labeled_place("lo_done", "LoDone", 0);
    let t_hi = builder.add_priority_transition("hi", "hi", 10);
    let t_lo = builder.add_priority_transition("lo", "lo", 0);
    builder.add_input(start, t_hi, 1);
    builder.add_output(t_hi, full, 1);
    builder.add_input(start, t_lo, 1);
    builder.add_output(t_lo, lo_done, 1);

    let model = builder.build_model();
    assert_eq!(model.net.enabled_with_priority(&model.initial), vec![t_lo]);

    let graph = model.explore_lpn(&AnalysisConfig::default());
    assert_eq!(graph.state_count(), 2);
    assert_eq!(graph.edge_count(), 1);
    assert_eq!(graph.states[1].tokens(lo_done), 1);
}

#[test]
fn from_trait_lifts_match_constructors() {
    let mut plain: Net<(), (), ()> = Net::new();
    let p0 = plain.add_place("p0", ());
    let t0 = plain.add_transition("t0", ());
    plain.add_arc(p0, t0, ArcDir::Input, 1, ());
    let plain_init = Marking::new(vec![1]);
    assert_eq!(
        UniversalNet::from(&plain),
        UniversalModel::from_plain_pt(&plain, plain_init.clone()).net
    );
    assert_eq!(
        UniversalModel::from((&plain, plain_init.clone())),
        UniversalModel::from_plain_pt(&plain, plain_init)
    );

    let mut lb: LabeledBuilder<String, String> = LabeledBuilder::new();
    let lp0 = lb.add_marked_place("p0", Tag("Ready".to_string()), 1);
    let lt0 = lb.add_transition("t0", Tag("go".to_string()));
    lb.add_input_arc(lp0, lt0, 1);
    let (labeled, labeled_init) = lb.build();
    assert_eq!(
        UniversalNet::from(&labeled),
        UniversalModel::from_labeled(&labeled, labeled_init.clone()).net
    );
    assert_eq!(
        UniversalModel::from((&labeled, labeled_init.clone())),
        UniversalModel::from_labeled(&labeled, labeled_init)
    );

    let mut pb = PtBuilder::new();
    let pp0 = pb.add_marked_place("p0", PtPlaceKind::control(ControlSub::FunctionStart), 1);
    let pt0 = pb.add_transition("t0", PtTransitionKind::new(TransitionType::Goto));
    pb.add_arc(pp0, pt0, ArcDir::Input, 1, ());
    let (pt_net, pt_init) = pb.build();
    assert_eq!(
        UniversalNet::from(&pt_net),
        UniversalModel::from_pt(&pt_net, pt_init.clone()).net
    );
    assert_eq!(
        UniversalModel::from((&pt_net, pt_init.clone())),
        UniversalModel::from_pt(&pt_net, pt_init)
    );
}
