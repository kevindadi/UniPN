use std::collections::{BTreeSet, VecDeque};

use unipn::analysis::invariants::{FarkasLimits, p_semiflows};
use unipn::{
    AnalysisConfig, ApproximationKind, CapacityPolicy, ControlSub, CtlFormula, Marking, Net,
    NetLike, PlaceRoleTag, ProfileFlag, Semantics, UnipnProfile, UniversalBuilder,
    UniversalModel, UniversalNet, UniversalPlace, check_ctl, check_stuttering_refinement, explore,
    find_deadlocks,
};
use unipn::net::ArcDir;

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
fn plain_pt_from_conversion_matches_structural_semantics() {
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

    let initial = Marking::new(vec![4, 1, 0, 2, 0]);
    let (expected_states, expected_edges) = manual_plain_pt_reachable(&net, &initial);

    let model = UniversalModel::from((&net, initial.clone()));
    assert_eq!(UniversalNet::from(&net), model.net);
    assert!(model.profiles.contains(ProfileFlag::Pt));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));
    assert!(model.degradations.is_exact());

    let graph = model.explore_lpn(&AnalysisConfig::default());
    let actual_states: BTreeSet<Vec<usize>> = graph.states.iter().map(|m| m.0.clone()).collect();
    assert_eq!(actual_states, expected_states);
    assert_eq!(graph.edge_count(), expected_edges);
    assert!(!graph.truncated);
}

#[test]
fn universal_lpn_reject_capacity_and_priority_view() {
    let mut b = UniversalBuilder::new();
    let start = b.add_marked_place(
        "start",
        UniversalPlace::labeled("Start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let full = b.add_bounded_place("full", "Full", 1, 1, CapacityPolicy::Reject);
    let end = b.add_marked_place(
        "end",
        UniversalPlace::labeled("End").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t_high = b.add_priority_transition("t_high", "blocked_high", 10);
    let t_low = b.add_priority_transition("t_low", "allowed_low", 1);
    b.add_input(start, t_high, 1);
    b.add_output(t_high, full, 1);
    b.add_input(start, t_low, 1);
    b.add_output(t_low, end, 1);

    let model = b.build_model();
    let init = model.initial_count_marking().unwrap();
    assert!(!model.net.can_fire(&init, t_high));
    assert!(model.net.can_fire(&init, t_low));

    let pview = model.net.with_priority();
    assert_eq!(pview.enabled(&init), vec![t_low]);

    let graph = explore(&pview, init, &AnalysisConfig::default());
    assert!(find_deadlocks(&graph, |m| model.net.is_deadlock(m)).is_empty());

    let (relaxed, step) = model.forget_priorities();
    assert_eq!(step.overall_kind(), ApproximationKind::OverApprox);
    assert!(!relaxed.profiles.contains(ProfileFlag::Priority));
    assert_eq!(relaxed.net.transitions[t_high.index()].kind.priority, 0);
}

#[test]
fn universal_lpn_supports_invariants_ctl_refinement_and_serde() {
    let mut b = UniversalBuilder::new();
    let p0 = b.add_marked_place(
        "p0",
        UniversalPlace::labeled("Ready").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let p1 = b.add_marked_place(
        "p1",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let t0 = b.add_labeled_transition("t0", "go");
    b.add_input(p0, t0, 1);
    b.add_output(t0, p1, 1);

    let model = b.build_model();
    assert_eq!(model.profiles, UnipnProfile::LPN);
    let flows = p_semiflows(&model.net, FarkasLimits::default()).unwrap();
    assert_eq!(flows.len(), 1);

    let graph = model.explore_lpn(&AnalysisConfig::default());
    let ctl = CtlFormula::Af {
        arg: Box::new(CtlFormula::Atom { atom: "done" }),
    };
    let res = check_ctl(&graph, &ctl, |m, _| m.tokens(p1) == 1, |a| (*a).to_string());
    assert!(res.satisfied);

    let edges: Vec<(usize, usize, Option<String>, usize)> = graph
        .edges
        .iter()
        .enumerate()
        .map(|(i, &(u, v, _))| (u, v, Some("go".to_string()), i))
        .collect();
    let abs_edges: Vec<(usize, usize, Option<String>)> = edges
        .iter()
        .map(|(u, v, l, _)| (*u, *v, l.clone()))
        .collect();
    let stut = check_stuttering_refinement(
        graph.state_count(),
        0,
        &edges,
        graph.state_count(),
        0,
        &abs_edges,
        |s| model.net.is_deadlock(&graph.states[s]),
        |s| model.net.is_deadlock(&graph.states[s]),
        |_| false,
        false,
    );
    assert!(stut.simulated);

    let json = serde_json::to_string(&model).unwrap();
    let decoded: UniversalModel = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, model);
}
