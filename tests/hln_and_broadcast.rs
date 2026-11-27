//! Tests for UniPN HLN (single-subnet color isolation + symmetry reduction),
//! first-class `ArcDir::Broadcast` (without Condvar resource places), and pure
//! logic-driven bug obligations (`unipn::analysis::obligations`).

use std::collections::BTreeMap;

use unipn::analysis::invariants::{p_invariant_status, p_semiflows, FarkasLimits, InvariantStatus};
use unipn::analysis::obligations::{
    check_hln_obligations, check_obligations_graph, BugKind, ObligationStateView,
};
use unipn::analysis::{AnalysisConfig, ReachabilityGraph, SearchStrategy};
use unipn::cvn::expr::{BoolExpr, CmpOp, ConcreteVal, Expr, Op, Val, VarUpdate};
use unipn::hln::{
    explore_hln, state_key, ControlToken, HlnArcKind, HlnBuilder, HlnFrame, HlnTransition,
    HlnTransitionKind, HlnVal, WaitTag,
};
use unipn::net::{ArcDir, ControlSub, PlaceId};

fn make_token(tid: u32, func: usize, pc: usize, local_val: i64) -> ControlToken {
    let mut locals = BTreeMap::new();
    locals.insert(0, HlnVal::Int(local_val));
    ControlToken {
        tid,
        entry_func: func,
        stack: vec![HlnFrame {
            frame_id: tid * 10,
            func,
            pc,
            locals,
            handles: BTreeMap::new(),
            ret: None,
        }],
        handle_children: BTreeMap::new(),
        held_locks: BTreeMap::new(),
        parent_scope: None,
        wait_tag: None,
    }
}

#[test]
fn hln_single_subnet_color_isolation_and_symmetry_reduction() {
    let mut b = HlnBuilder::new();
    let p_start = b.add_control_place("worker@s0", ControlSub::FunctionStart);
    let p_mid = b.add_control_place("worker@s1", ControlSub::BasicBlock);
    let p_end = b.add_control_place("worker@end", ControlSub::FunctionEnd);
    let m = b.add_mutex(0, "m");
    let count = b.add_var(1, "count", HlnVal::Int(0));

    // Strictly ONE subnet for `worker`, shared by t0 and t1 via ControlToken colors.
    let mut tr_lock = HlnTransition::new(HlnTransitionKind::Lock);
    tr_lock.resource_id = Some(0);
    tr_lock.resource_name = Some("m".into());
    let t_acq = b.add_transition("worker@acquire", tr_lock);
    b.add_arc(p_start, t_acq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(m, t_acq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_mid, t_acq, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut tr_unlock = HlnTransition::new(HlnTransitionKind::Unlock);
    tr_unlock.resource_id = Some(0);
    tr_unlock.resource_name = Some("m".into());
    tr_unlock.writes_vars.push(1);
    let t_rel = b.add_transition("worker@release", tr_unlock);
    b.add_arc(p_mid, t_rel, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(m, t_rel, ArcDir::Output, 1, HlnArcKind::Plain);
    let mut upd = VarUpdate::new();
    upd.insert(
        "count".into(),
        Expr::BinOp {
            op: Op::Add,
            lhs: Box::new(Expr::Ref("count".into())),
            rhs: Box::new(Expr::Lit(Val::Concrete(ConcreteVal::Int(1)))),
        },
    );
    b.add_update_arc(t_rel, count, Some(upd));
    b.add_arc(p_end, t_rel, ArcDir::Output, 1, HlnArcKind::Plain);

    // Spawn two threads directly on the single subnet, keeping different private local payloads.
    b.spawn_initial_token(p_start, make_token(0, 0, 0, 100));
    b.spawn_initial_token(p_start, make_token(1, 0, 0, 200));
    let (net, init) = b.build();

    let g = explore_hln(
        &net,
        init.clone(),
        &AnalysisConfig {
            max_states: 512,
            strategy: SearchStrategy::Bfs,
        },
    );
    assert!(!g.truncated);
    let final_st = g
        .states
        .iter()
        .find(|st| st.tokens_at(p_end).len() == 2)
        .expect("both threads must finish");
    assert_eq!(final_st.vars.get(&1), Some(&HlnVal::Int(2)));
    let end_locals: Vec<i64> = final_st
        .tokens_at(p_end)
        .iter()
        .map(|t| t.stack[0].locals[&0].as_int().unwrap())
        .collect();
    assert!(end_locals.contains(&100));
    assert!(end_locals.contains(&200));

    // Symmetry check: permuting identical thread tokens + shifting IDs produces the same `state_key`.
    let mut s_a = init.clone();
    s_a.drain_control_tokens(p_start);
    s_a.put_control_token(p_start, make_token(3, 0, 0, 42));
    s_a.put_control_token(p_start, make_token(7, 0, 0, 99));
    let mut s_b = init;
    s_b.drain_control_tokens(p_start);
    s_b.put_control_token(p_start, make_token(99, 0, 0, 99));
    s_b.put_control_token(p_start, make_token(12, 0, 0, 42));
    assert_eq!(state_key(&s_a), state_key(&s_b));
}

#[test]
fn broadcast_moves_0_1_n_waiters_and_preserves_p_invariants() {
    let mut b = HlnBuilder::new();
    let p_loop = b.add_control_place("consumer@loop", ControlSub::BasicBlock);
    let p_wait = b.add_control_place("consumer@s1:waiting", ControlSub::BasicBlock);
    let p_reacq = b.add_control_place("consumer@s1:reacquire", ControlSub::BasicBlock);
    let p_notif_0 = b.add_control_place("notifier@s0", ControlSub::FunctionStart);
    let p_notif_end = b.add_control_place("notifier@end", ControlSub::FunctionEnd);

    let t_enter = b.add_transition(
        "consumer@enter_wait",
        HlnTransition::new(HlnTransitionKind::CondvarWaitEnter),
    );
    b.add_arc(p_loop, t_enter, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_wait, t_enter, ArcDir::Output, 1, HlnArcKind::Plain);

    let t_reacq = b.add_transition(
        "consumer@reacquire",
        HlnTransition::new(HlnTransitionKind::CondvarReacquire),
    );
    b.add_arc(p_reacq, t_reacq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_loop, t_reacq, ArcDir::Output, 1, HlnArcKind::Plain);

    let t_bcast = b.add_transition(
        "notifier@notify_all",
        HlnTransition::new(HlnTransitionKind::CondvarNotifyAll),
    );
    b.add_arc(p_notif_0, t_bcast, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_notif_end, t_bcast, ArcDir::Output, 1, HlnArcKind::Plain);
    b.add_arc(
        p_wait,
        t_bcast,
        ArcDir::Broadcast { to: p_reacq },
        1,
        HlnArcKind::Plain,
    );

    // Confirm no Condvar resource place exists and P-semiflow on {loop, waiting, reacquire} holds.
    let (net_0, mut st_0) = b.build();
    assert!(!net_0
        .places
        .iter()
        .any(|p| format!("{:?}", p.kind).contains("Condvar")));
    let flows = p_semiflows(&net_0, FarkasLimits::default()).expect("p-semiflows");
    let wait_flow = flows
        .iter()
        .find(|f| f.coefficient(p_wait) > 0 && f.coefficient(p_reacq) > 0)
        .expect("broadcast source and dest must share conservation law");
    assert_eq!(
        p_invariant_status(&net_0, wait_flow, &st_0.marking),
        InvariantStatus::Holds
    );

    // Case 1: 0 waiters -> Broadcast fires cleanly and notifier progresses.
    st_0.put_control_token(p_notif_0, make_token(0, 1, 0, 0));
    let succ_0 = net_0.enabled_colored(&st_0);
    assert_eq!(succ_0.len(), 1);
    assert_eq!(succ_0[0].2.tokens_at(p_reacq).len(), 0);
    assert_eq!(succ_0[0].2.tokens_at(p_notif_end).len(), 1);

    // Case 2: 1 waiter -> Broadcast (among enabled transitions) moves 1 waiter to reacquire.
    let mut st_1 = st_0.clone();
    st_1.put_control_token(p_wait, make_token(1, 0, 1, 1));
    let bcast_1 = net_0
        .enabled_colored(&st_1)
        .into_iter()
        .find(|(tid, _, _)| *tid == t_bcast)
        .expect("broadcast enabled with 1 waiter");
    assert_eq!(bcast_1.2.tokens_at(p_wait).len(), 0);
    assert_eq!(bcast_1.2.tokens_at(p_reacq).len(), 1);

    // Case 3: N=3 waiters -> moves all 3 waiters in ONE Broadcast firing and preserves P-invariant.
    let mut st_3 = st_0;
    for tid in 1..=3 {
        st_3.put_control_token(p_wait, make_token(tid, 0, 1, tid as i64));
    }
    let init_sum = wait_flow.weighted_sum(&st_3.marking).unwrap();
    let bcast_3 = net_0
        .enabled_colored(&st_3)
        .into_iter()
        .find(|(tid, _, _)| *tid == t_bcast)
        .expect("broadcast enabled with 3 waiters");
    assert_eq!(bcast_3.2.tokens_at(p_wait).len(), 0);
    assert_eq!(bcast_3.2.tokens_at(p_reacq).len(), 3);
    assert_eq!(
        wait_flow.weighted_sum(&bcast_3.2.marking).unwrap(),
        init_sum
    );
}

#[test]
fn obligations_clean_condvar_wait_loop_has_zero_false_positives() {
    let mut b = HlnBuilder::new();
    let m = b.add_mutex(0, "m");
    let ready = b.add_var(1, "ready", HlnVal::Int(0));

    let p_p0 = b.add_control_place("prod@s0", ControlSub::FunctionStart);
    let p_p1 = b.add_control_place("prod@s1", ControlSub::BasicBlock);
    let p_p2 = b.add_control_place("prod@s2", ControlSub::BasicBlock);
    let p_pend = b.add_control_place("prod@end", ControlSub::FunctionEnd);

    let p_c0 = b.add_control_place("cons@s0", ControlSub::FunctionStart);
    let p_cloop = b.add_control_place("cons@loop", ControlSub::BasicBlock);
    let p_cwait = b.add_control_place("cons@wait", ControlSub::BasicBlock);
    let p_creacq = b.add_control_place("cons@reacquire", ControlSub::BasicBlock);
    let p_cexit = b.add_control_place("cons@exit", ControlSub::BasicBlock);
    let p_cend = b.add_control_place("cons@end", ControlSub::FunctionEnd);

    let mut mp_acq = HlnTransition::new(HlnTransitionKind::Lock);
    mp_acq.resource_id = Some(0);
    let t_p_acq = b.add_transition("prod@lock", mp_acq);
    b.add_arc(p_p0, t_p_acq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(m, t_p_acq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_p1, t_p_acq, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut mp_bcast = HlnTransition::new(HlnTransitionKind::CondvarNotifyAll);
    mp_bcast.condvar_id = Some(2);
    mp_bcast.writes_vars.push(1);
    let t_p_bcast = b.add_transition("prod@set_ready_and_notify_all", mp_bcast);
    b.add_arc(p_p1, t_p_bcast, ArcDir::Input, 1, HlnArcKind::Plain);
    let mut set_ready = VarUpdate::new();
    set_ready.insert(
        "ready".into(),
        Expr::Lit(Val::Concrete(ConcreteVal::Int(1))),
    );
    b.add_update_arc(t_p_bcast, ready, Some(set_ready));
    b.add_arc(
        p_cwait,
        t_p_bcast,
        ArcDir::Broadcast { to: p_creacq },
        1,
        HlnArcKind::Plain,
    );
    b.add_arc(p_p2, t_p_bcast, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut mp_rel = HlnTransition::new(HlnTransitionKind::Unlock);
    mp_rel.resource_id = Some(0);
    let t_p_rel = b.add_transition("prod@unlock", mp_rel);
    b.add_arc(p_p2, t_p_rel, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(m, t_p_rel, ArcDir::Output, 1, HlnArcKind::Plain);
    b.add_arc(p_pend, t_p_rel, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut mc_acq = HlnTransition::new(HlnTransitionKind::Lock);
    mc_acq.resource_id = Some(0);
    let t_c_acq = b.add_transition("cons@lock", mc_acq);
    b.add_arc(p_c0, t_c_acq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(m, t_c_acq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_cloop, t_c_acq, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut mc_wait = HlnTransition::new(HlnTransitionKind::CondvarWaitEnter);
    mc_wait.resource_id = Some(0);
    mc_wait.condvar_id = Some(2);
    mc_wait.reads_vars.push(1);
    let t_c_wait = b.add_transition("cons@wait", mc_wait);
    b.add_guard_arc(
        p_cloop,
        t_c_wait,
        BoolExpr::Cmp {
            op: CmpOp::Eq,
            lhs: Box::new(Expr::Ref("ready".into())),
            rhs: Box::new(Expr::Lit(Val::Concrete(ConcreteVal::Int(0)))),
        },
    );
    b.add_arc(m, t_c_wait, ArcDir::Output, 1, HlnArcKind::Plain);
    b.add_arc(p_cwait, t_c_wait, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut mc_reacq = HlnTransition::new(HlnTransitionKind::CondvarReacquire);
    mc_reacq.resource_id = Some(0);
    mc_reacq.condvar_id = Some(2);
    let t_c_reacq = b.add_transition("cons@reacquire", mc_reacq);
    b.add_arc(p_creacq, t_c_reacq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(m, t_c_reacq, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_cloop, t_c_reacq, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut mc_done = HlnTransition::new(HlnTransitionKind::Sequential);
    mc_done.reads_vars.push(1);
    let t_c_done = b.add_transition("cons@ready_ok", mc_done);
    b.add_guard_arc(
        p_cloop,
        t_c_done,
        BoolExpr::Cmp {
            op: CmpOp::Ne,
            lhs: Box::new(Expr::Ref("ready".into())),
            rhs: Box::new(Expr::Lit(Val::Concrete(ConcreteVal::Int(0)))),
        },
    );
    b.add_arc(p_cexit, t_c_done, ArcDir::Output, 1, HlnArcKind::Plain);

    let mut mc_rel = HlnTransition::new(HlnTransitionKind::Unlock);
    mc_rel.resource_id = Some(0);
    let t_c_rel = b.add_transition("cons@unlock", mc_rel);
    b.add_arc(p_cexit, t_c_rel, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(m, t_c_rel, ArcDir::Output, 1, HlnArcKind::Plain);
    b.add_arc(p_cend, t_c_rel, ArcDir::Output, 1, HlnArcKind::Plain);

    b.spawn_initial_token(p_p0, make_token(0, 0, 0, 0));
    b.spawn_initial_token(p_c0, make_token(1, 1, 0, 0));

    let (net, init) = b.build();
    let graph = explore_hln(
        &net,
        init,
        &AnalysisConfig {
            max_states: 256,
            strategy: SearchStrategy::Bfs,
        },
    );
    assert!(!graph.truncated);

    let report = check_hln_obligations(&net, &graph, &[]);
    assert!(
        report.ok,
        "unexpected obligation violations: {:?}",
        report.violations
    );
    assert!(report.violations.is_empty());
}

#[test]
fn obligations_detect_lost_wakeup_without_error_places() {
    let mut b = HlnBuilder::new();
    let p_n0 = b.add_control_place("notif@s0", ControlSub::FunctionStart);
    let p_nend = b.add_control_place("notif@end", ControlSub::FunctionEnd);
    let p_w0 = b.add_control_place("wait@s0", ControlSub::FunctionStart);
    let p_wwait = b.add_control_place("wait@s1:wait", ControlSub::BasicBlock);
    let p_wreacq = b.add_control_place("wait@s1:reacquire", ControlSub::BasicBlock);

    let mut tn = HlnTransition::new(HlnTransitionKind::CondvarNotifyAll);
    tn.condvar_id = Some(0);
    let t_notify = b.add_transition("notif@notify_all", tn);
    b.add_arc(p_n0, t_notify, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_nend, t_notify, ArcDir::Output, 1, HlnArcKind::Plain);
    b.add_arc(
        p_wwait,
        t_notify,
        ArcDir::Broadcast { to: p_wreacq },
        1,
        HlnArcKind::Plain,
    );

    let mut tw = HlnTransition::new(HlnTransitionKind::CondvarWaitEnter);
    tw.condvar_id = Some(0);
    tw.resource_id = Some(0);
    let t_wait = b.add_transition("wait@enter", tw);
    b.add_arc(p_w0, t_wait, ArcDir::Input, 1, HlnArcKind::Plain);
    b.add_arc(p_wwait, t_wait, ArcDir::Output, 1, HlnArcKind::Plain);

    b.spawn_initial_token(p_n0, make_token(0, 0, 0, 0));
    b.spawn_initial_token(p_w0, make_token(1, 1, 0, 0));

    let (net, init) = b.build();

    let s0 = init.clone();
    let mut s1 = init.clone();
    s1.take_control_token(p_n0, 0);
    s1.put_control_token(p_nend, make_token(0, 0, 1, 0));
    s1.finished.insert(0);

    let mut s2 = s1.clone();
    s2.take_control_token(p_w0, 1);
    let mut wt = make_token(1, 1, 1, 0);
    wt.wait_tag = Some(WaitTag::Condvar {
        condvar: 0,
        lock: 0,
    });
    s2.put_control_token(p_wwait, wt);

    let mut s3 = init;
    s3.take_control_token(p_w0, 1);
    let mut wt_early = make_token(1, 1, 1, 0);
    wt_early.wait_tag = Some(WaitTag::Condvar {
        condvar: 0,
        lock: 0,
    });
    s3.put_control_token(p_wwait, wt_early);

    let mut s4 = s3.clone();
    s4.take_control_token(p_n0, 0);
    s4.put_control_token(p_nend, make_token(0, 0, 1, 0));
    s4.finished.insert(0);
    s4.take_control_token(p_wwait, 1);
    let mut rew = make_token(1, 1, 1, 0);
    rew.wait_tag = None;
    s4.put_control_token(p_wreacq, rew);
    s4.finished.insert(1);

    let g = ReachabilityGraph::from_parts(
        vec![s0, s1, s2, s3, s4],
        vec![
            (0, 1, t_notify),
            (1, 2, t_wait),
            (0, 3, t_wait),
            (3, 4, t_notify),
        ],
        0,
        vec![2],
        false,
        vec![
            None,
            Some((0, t_notify)),
            Some((1, t_wait)),
            Some((0, t_wait)),
            Some((3, t_notify)),
        ],
    );
    let report = check_hln_obligations(&net, &g, &[BugKind::LostWakeup]);
    assert!(!report.ok);
    assert!(report.violations.iter().any(|v| v.kind == BugKind::LostWakeup));
}

struct MockObligationView {
    contend_enabled: bool,
    double_lock: bool,
    resource_leak: bool,
    data_race: bool,
    partial_deadlock: bool,
    wake_starvation: bool,
}

impl ObligationStateView for MockObligationView {
    fn is_deadlock_state(&self, _state_idx: usize) -> bool {
        false
    }

    fn all_threads_finished(&self, state_idx: usize) -> bool {
        self.resource_leak && state_idx == 1
    }

    fn all_locks_restored(&self, state_idx: usize) -> bool {
        !(self.resource_leak && state_idx == 1)
    }

    fn thread_ids(&self, _state_idx: usize) -> Vec<u32> {
        vec![0, 1]
    }

    fn thread_active(&self, state_idx: usize, tid: u32) -> bool {
        if self.partial_deadlock {
            tid == 1 || state_idx == 0
        } else {
            true
        }
    }

    fn condvar_wait_sites(&self, _state_idx: usize) -> Vec<(u32, PlaceId)> {
        if self.wake_starvation {
            vec![(1, PlaceId(10))]
        } else {
            Vec::new()
        }
    }

    fn at_condvar_wait(&self, _state_idx: usize, tid: u32, place: PlaceId) -> bool {
        self.wake_starvation && tid == 1 && place == PlaceId(10)
    }

    fn contend_sites(&self, _state_idx: usize) -> Vec<(u32, PlaceId)> {
        vec![(1, PlaceId(5))]
    }

    fn at_contend(&self, _state_idx: usize, tid: u32, place: PlaceId) -> bool {
        tid == 1 && place == PlaceId(5)
    }

    fn contend_resume_enabled(&self, _state_idx: usize, tid: u32, place: PlaceId) -> bool {
        self.contend_enabled && tid == 1 && place == PlaceId(5)
    }

    fn double_lock_detail(&self, state_idx: usize) -> Option<(u32, String)> {
        (self.double_lock && state_idx == 1).then(|| (0, "main::m".into()))
    }

    fn data_race_detail(&self, state_idx: usize) -> Option<String> {
        (self.data_race && state_idx == 1).then(|| "main::x".into())
    }
}

#[test]
fn obligations_cover_compassion_starvation_partial_deadlock_double_lock_leak_and_race() {
    let edges = vec![(0, 1, 0), (1, 1, 1)];

    let fair_view = MockObligationView {
        contend_enabled: true,
        double_lock: false,
        resource_leak: false,
        data_race: false,
        partial_deadlock: false,
        wake_starvation: false,
    };
    let rep_fair = check_obligations_graph(
        2,
        0,
        &edges,
        false,
        &[BugKind::AcquireStarvation],
        &fair_view,
    );
    assert!(
        rep_fair.ok,
        "Compassion should rule out unfair perpetual lock bypass: {:?}",
        rep_fair
    );

    let starved_view = MockObligationView {
        contend_enabled: false,
        ..fair_view
    };
    let rep_starved = check_obligations_graph(
        2,
        0,
        &edges,
        false,
        &[BugKind::AcquireStarvation],
        &starved_view,
    );
    assert!(rep_starved
        .violations
        .iter()
        .any(|v| v.kind == BugKind::AcquireStarvation));

    let all_bugs_view = MockObligationView {
        contend_enabled: false,
        double_lock: true,
        resource_leak: true,
        data_race: true,
        partial_deadlock: true,
        wake_starvation: true,
    };
    let rep_bugs = check_obligations_graph(
        2,
        0,
        &edges,
        false,
        &[
            BugKind::PartialDeadlock,
            BugKind::WakeStarvation,
            BugKind::AcquireStarvation,
            BugKind::ResourceLeak,
            BugKind::DoubleLock,
            BugKind::DataRace,
        ],
        &all_bugs_view,
    );
    assert!(!rep_bugs.ok);
    for expected in [
        BugKind::PartialDeadlock,
        BugKind::WakeStarvation,
        BugKind::AcquireStarvation,
        BugKind::ResourceLeak,
        BugKind::DoubleLock,
        BugKind::DataRace,
    ] {
        assert!(
            rep_bugs.violations.iter().any(|v| v.kind == expected),
            "expected {:?} in {:?}",
            expected,
            rep_bugs.violations
        );
    }

    let rep_trunc = check_obligations_graph(
        2,
        0,
        &edges,
        true,
        &[BugKind::AcquireStarvation],
        &fair_view,
    );
    assert!(!rep_trunc.ok);
    assert!(rep_trunc.inconclusive);
}
