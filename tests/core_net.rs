use unipn::{
    AnalysisConfig, BugKind, ControlSub, IncidenceMatrix, Marking, Net, ObligationStateView,
    PlaceId, PlaceRoleTag, UniversalBuilder, UniversalPlace, check_obligations_graph,
    conflict_sets, explore, find_deadlocks, unfired_transitions,
};

#[test]
fn generic_net_firing_broadcast_and_incidence() {
    let mut b = UniversalBuilder::new();
    let start = b.add_marked_place(
        "start",
        UniversalPlace::labeled("start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let wait = b.add_marked_place(
        "wait",
        UniversalPlace::labeled("wait").with_role(PlaceRoleTag::Resource),
        3,
    );
    let wake = b.add_marked_place(
        "wake",
        UniversalPlace::labeled("wake").with_role(PlaceRoleTag::Resource),
        0,
    );
    let end = b.add_marked_place(
        "end",
        UniversalPlace::labeled("end").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let dead = b.add_labeled_transition("dead", "unreachable");
    let t_bcast = b.add_labeled_transition("notify_all", "notify");
    b.add_input(start, t_bcast, 1);
    b.add_broadcast(wait, t_bcast, wake);
    b.add_output(t_bcast, end, 1);
    b.add_input(wake, dead, 4);

    let model = b.build_model();
    let graph = explore(&model.net, model.initial.clone(), &AnalysisConfig::default());
    assert_eq!(graph.state_count(), 2);
    assert_eq!(graph.states[1].tokens(wait), 0);
    assert_eq!(graph.states[1].tokens(wake), 3);
    assert!(find_deadlocks(&graph, |m| model.net.is_deadlock(m)).is_empty());
    assert_eq!(unfired_transitions(&model.net, &graph), vec![dead]);

    let matrix: IncidenceMatrix = model.net.incidence_matrix();
    assert_eq!(matrix.get(start, t_bcast), -1);
    assert_eq!(matrix.get(end, t_bcast), 1);
    assert!(conflict_sets(&model.net).is_empty());

    let bare: Net<(), (), ()> = Net::new();
    assert_eq!(bare.num_places(), 0);
    assert_eq!(Marking::new(vec![]).0.len(), 0);
}

struct SampleObligationView;

impl ObligationStateView for SampleObligationView {
    fn is_deadlock_state(&self, state_idx: usize) -> bool {
        state_idx == 2
    }
    fn all_threads_finished(&self, state_idx: usize) -> bool {
        state_idx == 1
    }
    fn all_locks_restored(&self, state_idx: usize) -> bool {
        state_idx != 2
    }
    fn thread_ids(&self, _state_idx: usize) -> Vec<u32> {
        vec![0]
    }
    fn thread_active(&self, state_idx: usize, _tid: u32) -> bool {
        state_idx == 0
    }
    fn condvar_wait_sites(&self, _state_idx: usize) -> Vec<(u32, PlaceId)> {
        vec![]
    }
    fn at_condvar_wait(&self, _state_idx: usize, _tid: u32, _place: PlaceId) -> bool {
        false
    }
    fn contend_sites(&self, _state_idx: usize) -> Vec<(u32, PlaceId)> {
        vec![]
    }
    fn at_contend(&self, _state_idx: usize, _tid: u32, _place: PlaceId) -> bool {
        false
    }
    fn double_lock_detail(&self, _state_idx: usize) -> Option<(u32, String)> {
        None
    }
    fn data_race_detail(&self, _state_idx: usize) -> Option<String> {
        None
    }
}

#[test]
fn generic_obligation_view_reports_deadlock() {
    let report = check_obligations_graph(
        3,
        0,
        &[(0, 1, 0), (0, 2, 1)],
        false,
        &[BugKind::Deadlock],
        &SampleObligationView,
    );
    assert!(!report.ok);
    assert!(report.violations.iter().any(|v| v.kind == BugKind::Deadlock));
}
