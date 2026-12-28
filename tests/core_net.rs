use unipn::{
    ActionTransition, AnalysisConfig, CtlFormula, IncidenceMatrix, LtlFormula, Marking, Net,
    NoFairnessAttribution, ObligationSpec, PlaceId, PlaceTokens, PtSchema, TokenBag, TransitionId,
    TransitionSystem, UniversalBuilder, check_ctl, check_ltl, check_net_refinement,
    check_obligations, conflict_sets, explore, explore_ts, find_deadlocks, unfired_transitions,
};

#[test]
fn generic_net_firing_broadcast_and_incidence() {
    let mut b = UniversalBuilder::new();
    let start = b.add_labeled_place("start", "start", 1);
    let wait = b.add_labeled_place("wait", "wait", 3);
    let wake = b.add_labeled_place("wake", "wake", 0);
    let end = b.add_labeled_place("end", "end", 0);
    let dead = b.add_labeled_transition("dead", "unreachable");
    let t_bcast = b.add_labeled_transition("notify_all", "notify");
    b.add_input(start, t_bcast, 1);
    b.add_broadcast(wait, t_bcast, wake);
    b.add_output(t_bcast, end, 1);
    b.add_input(wake, dead, 4);

    let model = b.build_model();
    let graph = explore(
        &model.net,
        model.initial_count_marking().unwrap(),
        &AnalysisConfig::default(),
    );
    assert_eq!(graph.state_count(), 2);
    assert_eq!(graph.states[1].tokens(wait), 0);
    assert_eq!(graph.states[1].tokens(wake), 3);
    assert!(find_deadlocks(&graph, |m| m.tokens(end) == 0).is_empty());
    assert_eq!(unfired_transitions(&model.net, &graph), vec![dead]);

    let matrix: IncidenceMatrix = model.net.incidence_matrix();
    assert_eq!(matrix.get(start, t_bcast), -1);
    assert_eq!(matrix.get(end, t_bcast), 1);
    assert!(conflict_sets(&model.net).is_empty());

    let bare: Net<PtSchema> = Net::new();
    assert_eq!(bare.num_places(), 0);
    assert_eq!(Marking::<usize>::new(vec![]).0.len(), 0);
}

#[test]
fn generic_obligation_check_reports_violation() {
    let mut b = UniversalBuilder::new();
    let p0 = b.add_labeled_place("p0", "p0", 1);
    let p1 = b.add_labeled_place("p1", "p1", 0);
    let t = b.add_labeled_transition("t", "t");
    b.add_input(p0, t, 1);
    b.add_output(t, p1, 1);
    let m = b.build_model();
    let graph = explore(
        &m.net,
        m.initial_count_marking().unwrap(),
        &AnalysisConfig::default(),
    );

    let report = check_obligations(
        &graph,
        &[ObligationSpec::Ctl {
            kind: "never_p1",
            label: "AG(!p1)".into(),
            formula: CtlFormula::Ag {
                arg: Box::new(CtlFormula::Not {
                    arg: Box::new(CtlFormula::Atom { atom: "p1" }),
                }),
            },
        }],
        |st, _| st.tokens(p1) > 0,
        |a| (*a).to_string(),
        &NoFairnessAttribution,
    );
    assert!(!report.ok);
    assert!(report.violations.iter().any(|v| v.kind == "never_p1"));
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BoundAction {
    tid: TransitionId,
    value: i64,
}

impl ActionTransition for BoundAction {
    fn transition_id(&self) -> TransitionId {
        self.tid
    }
}

struct BagSystem {
    src: PlaceId,
    dst: PlaceId,
    tid: TransitionId,
}

impl TransitionSystem for BagSystem {
    type State = Marking<TokenBag<i64>>;
    type Action = BoundAction;

    fn enabled_actions(&self, state: &Self::State) -> Vec<Self::Action> {
        state[self.src]
            .distinct_values()
            .map(|&v| BoundAction {
                tid: self.tid,
                value: v,
            })
            .collect()
    }

    fn fire_action(&self, state: &Self::State, action: &Self::Action) -> Option<Self::State> {
        let mut next = state.clone();
        if !next.get_mut(self.src)?.remove(&action.value, 1) {
            return None;
        }
        next.get_mut(self.dst)?.insert(action.value * 2, 1);
        Some(next)
    }
}

#[test]
fn token_bag_and_action_generic_transition_system() {
    let mut bag = TokenBag::from_tokens([2i64, 5, 2]);
    assert_eq!(bag.count_of(&2), 2);
    assert_eq!(bag.total_count(), 3);
    assert_eq!(bag.token_count(), Some(3));
    assert!(!bag.is_empty_place());
    assert!(bag.remove(&2, 1));
    assert!(!bag.remove(&9, 1));
    assert_eq!(bag.total_count(), 2);

    let other = TokenBag::singleton(5i64);
    let added = bag.checked_add_bag(&other).unwrap();
    assert_eq!(added.count_of(&5), 2);
    let subbed = added.checked_sub_bag(&bag).unwrap();
    assert_eq!(subbed, other);
    assert!(other.checked_sub_bag(&bag).is_none());

    let mut b = UniversalBuilder::new();
    let src = b.add_labeled_place("src", "src", 0);
    let dst = b.add_labeled_place("dst", "dst", 0);
    let tid = b.add_labeled_transition("double", "double");
    b.add_input(src, tid, 1);
    b.add_output(tid, dst, 1);
    let model = b.build_model();

    let init = Marking::new(vec![bag, TokenBag::new()]);
    assert!(!init.is_empty());
    assert_eq!(init.to_count_marking(), Some(Marking::new(vec![2, 0])));

    let sys = BagSystem { src, dst, tid };
    let graph = explore_ts(&sys, init, &AnalysisConfig::default());
    assert_eq!(graph.state_count(), 4);
    assert!(unfired_transitions(&model.net, &graph).is_empty());

    let ctl = check_ctl(
        &graph,
        &CtlFormula::Ef {
            arg: Box::new(CtlFormula::Atom { atom: 10i64 }),
        },
        |m, target| m[dst].contains(target, 1),
        |v| format!("has_{v}"),
    );
    assert!(ctl.satisfied);

    let ltl = check_ltl(
        &graph,
        &LtlFormula::Eventually {
            arg: Box::new(LtlFormula::Atom { atom: 4i64 }),
        },
        &[],
        |m, target| m[dst].contains(target, 1),
        |v| format!("has_{v}"),
    );
    assert!(ltl.satisfied);

    let refl = check_net_refinement(
        &graph,
        &graph,
        |t| Some(t.index()),
        |t| Some(t.index()),
        |_| false,
        |_| false,
        |_| false,
        |_| false,
    );
    assert!(refl.simulated);
}

#[test]
fn explore_ts_max_states_zero_does_not_panic() {
    let mut b = UniversalBuilder::new();
    let p = b.add_labeled_place("p", "p", 1);
    let model = b.build_model();
    let init = model.initial_count_marking().unwrap();
    let graph = explore(
        &model.net,
        init.clone(),
        &AnalysisConfig {
            max_states: 0,
            ..AnalysisConfig::default()
        },
    );
    assert_eq!(graph.state_count(), 0);
    assert_eq!(graph.edge_count(), 0);
    assert!(graph.truncated);

    let sys = BagSystem {
        src: p,
        dst: p,
        tid: TransitionId(0),
    };
    let ts_graph = explore_ts(
        &sys,
        Marking::new(vec![TokenBag::singleton(1i64)]),
        &AnalysisConfig {
            max_states: 0,
            ..AnalysisConfig::default()
        },
    );
    assert_eq!(ts_graph.state_count(), 0);
    assert_eq!(ts_graph.edge_count(), 0);
    assert!(ts_graph.truncated);
}
