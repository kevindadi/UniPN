use std::collections::BTreeMap;

use unipn::net::ArcDir;
use unipn::{
    ApproximationKind, ArcDataSpec, ArcTiming, BoolExpr, CapacityPolicy, ClockPolicy, CmpOp,
    ColorSort, ControlSub, ControlToken, CvnBuilder, CvnTransition, DataStoreSpec, Distribution,
    Expr, HlnArcKind, HlnBuilder, HlnTransition, HlnTransitionKind, HlnVal, Interval, Op,
    PlaceClass, PlaceKind, ProfileFlag, ResourceType, TimingSpec, TransitionDataSpec,
    TransitionKind, TransitionRole, UnipnProfile, UniversalBuilder, UniversalModel, UniversalNet,
    Val,
};

fn sample_token(tid: u32, entry_func: usize) -> ControlToken {
    ControlToken {
        tid,
        entry_func,
        stack: Vec::new(),
        handle_children: BTreeMap::new(),
        held_locks: BTreeMap::new(),
        parent_scope: None,
        wait_tag: None,
    }
}

#[test]
fn cvn_net_lossless_lift_preserves_roles_capacities_guards_updates_drop_vars_and_store() {
    let mut cb = CvnBuilder::new();
    let start = cb.add_marked_place("start", PlaceKind::Control(ControlSub::FunctionStart), 1);
    let mid = cb.add_place("mid", PlaceKind::Control(ControlSub::BasicBlock));
    let end = cb.add_place("end", PlaceKind::Control(ControlSub::FunctionEnd));
    let mtx = cb.add_marked_place("mtx", PlaceKind::Resource(ResourceType::Mutex), 1);
    let ch = cb.add_place(
        "ch",
        PlaceKind::Resource(ResourceType::Channel { capacity: 2 }),
    );

    let t_lock = cb.add_transition("t_lock", CvnTransition::new(TransitionKind::Lock));
    cb.set_scope(t_lock, "worker");
    cb.set_anchor(t_lock, "sid_1");
    cb.set_anchor(t_lock, "sid_2");
    cb.set_family(t_lock, "fam_a");

    let guard = BoolExpr::Cmp {
        op: CmpOp::Lt,
        lhs: Box::new(Expr::Ref("count".to_string())),
        rhs: Box::new(Expr::Lit(Val::int(3))),
    };
    let update = BTreeMap::from([(
        "count".to_string(),
        Expr::BinOp {
            op: Op::Add,
            lhs: Box::new(Expr::Ref("count".to_string())),
            rhs: Box::new(Expr::Lit(Val::int(1))),
        },
    )]);
    cb.add_input_arc(start, t_lock, 1, guard.clone());
    cb.add_input_arc(mtx, t_lock, 1, BoolExpr::True);
    cb.add_output_arc(t_lock, mid, 1, Some(update.clone()));
    cb.add_scope_end_arc(t_lock, end, 1, vec!["tmp".to_string()]);
    cb.add_output_arc(t_lock, ch, 1, None);
    cb.add_variable("count", Val::int(0));
    cb.set_variable_domain("count", 0, 5);

    let (cvn, init) = cb.build();
    let model = UniversalModel::from_cvn(&cvn, init.clone());
    assert!(model.degradations.is_exact());
    assert!(model.profiles.contains(ProfileFlag::Pt));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.profiles.contains(ProfileFlag::Data));
    assert!(!model.profiles.contains(ProfileFlag::Color));
    assert_eq!(UniversalNet::from(&cvn), model.net);
    assert_eq!(UniversalModel::from((&cvn, init)), model);

    assert_eq!(model.net.place(mtx).unwrap().kind.capacity, Some(1));
    assert_eq!(
        model.net.place(mtx).unwrap().kind.capacity_policy,
        CapacityPolicy::Reject
    );
    assert_eq!(model.net.place(ch).unwrap().kind.capacity, Some(2));
    assert!(model.net.is_resource(mtx));
    assert!(model.net.is_terminal(end));
    assert!(model.net.transition(t_lock).unwrap().kind.is_acquire());

    let meta = &model.net.transition(t_lock).unwrap().kind.metadata;
    assert_eq!(meta.get("cvn.scope").map(String::as_str), Some("worker"));
    assert_eq!(meta.get("cvn.anchors").map(String::as_str), Some("sid_1,sid_2"));
    assert_eq!(meta.get("cvn.family").map(String::as_str), Some("fam_a"));

    assert_eq!(model.data_store.init_vars.get("count"), Some(&HlnVal::int(0)));
    assert_eq!(model.data_store.domains.get("count"), Some(&(0, 5)));

    let has_guard = model
        .net
        .arcs()
        .iter()
        .any(|a| a.kind.data.as_ref().and_then(|d| d.guard.as_ref()) == Some(&guard));
    let has_update = model
        .net
        .arcs()
        .iter()
        .any(|a| a.kind.data.as_ref().and_then(|d| d.update.as_ref()) == Some(&update));
    let has_drop = model
        .net
        .arcs()
        .iter()
        .any(|a| a.kind.data.as_ref().is_some_and(|d| d.drop_vars == vec!["tmp".to_string()]));
    assert!(has_guard && has_update && has_drop);
}

#[test]
fn hln_net_lossless_lift_preserves_color_sorts_tokens_vars_havoc_and_roles() {
    let mut hb = HlnBuilder::new();
    let start = hb.add_control_place("start", ControlSub::FunctionStart);
    let end = hb.add_control_place("end", ControlSub::FunctionEnd);
    let mtx = hb.add_mutex(1, "mtx");
    let var_x = hb.add_var(7, "x", HlnVal::int(42));

    let tok = sample_token(0, 0);
    hb.spawn_initial_token(start, tok.clone());

    let mut t_meta = HlnTransition::new(HlnTransitionKind::VarWrite);
    t_meta.reads_vars = vec![7];
    t_meta.writes_vars = vec![7, 99];
    t_meta.milestone = Some("m_written".to_string());
    let t_write = hb.add_transition("t_write", t_meta);

    let guard = BoolExpr::Cmp {
        op: CmpOp::Eq,
        lhs: Box::new(Expr::Ref("x".to_string())),
        rhs: Box::new(Expr::Lit(Val::int(42))),
    };
    hb.add_guard_arc(start, t_write, guard);
    hb.add_arc(
        var_x,
        t_write,
        ArcDir::Output,
        1,
        HlnArcKind::Havoc(vec!["x".to_string()]),
    );
    hb.add_update_arc(
        t_write,
        end,
        Some(BTreeMap::from([("x".to_string(), Expr::Lit(Val::int(1)))])),
    );

    let (hln, init) = hb.build();
    let model = UniversalModel::from_hln(&hln, init.clone());
    assert!(model.degradations.is_exact());
    assert!(model.profiles.contains(ProfileFlag::Color));
    assert!(model.profiles.contains(ProfileFlag::Data));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert_eq!(UniversalNet::from(&hln), model.net);
    assert_eq!(UniversalModel::from((&hln, init)), model);

    assert_eq!(
        model.net.place(start).unwrap().kind.color_sort,
        Some(ColorSort::ThreadToken)
    );
    assert_eq!(
        model.net.place(var_x).unwrap().kind.color_sort,
        Some(ColorSort::Named("HlnVal".to_string()))
    );
    assert_eq!(
        model.net.place(mtx).unwrap().kind.color_sort,
        Some(ColorSort::Dot)
    );
    assert_eq!(model.data_store.initial_tokens.get(&start), Some(&vec![tok]));
    assert_eq!(model.data_store.init_vars.get("x"), Some(&HlnVal::int(42)));

    let t_data = model.net.transition(t_write).unwrap().kind.data.as_ref().unwrap();
    assert_eq!(t_data.reads_vars, vec!["x".to_string()]);
    assert_eq!(t_data.writes_vars, vec!["x".to_string(), "var_99".to_string()]);
    assert_eq!(
        model
            .net
            .transition(t_write)
            .unwrap()
            .kind
            .metadata
            .get("hln.milestone")
            .map(String::as_str),
        Some("m_written")
    );
    assert!(
        model
            .net
            .arcs()
            .iter()
            .any(|a| a.kind.data.as_ref().is_some_and(|d| d.havoc_vars == vec!["x".to_string()]))
    );
    let _ = PlaceClass::<()>::RESOURCE;
}

#[test]
fn forget_data_and_forget_color_are_orthogonal_and_clear_payloads() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_colored_place("p0", "P0", 1, ColorSort::Int { domain: Some((0, 10)) });
    let p1 = builder.add_labeled_place("p1", "P1", 0);
    let t0 = builder.add_timed_transition("t0", "step", TimingSpec::interval(Interval::closed(1, 2)));
    builder.net_mut().transitions[t0.index()].kind.data = Some(
        TransitionDataSpec::default()
            .with_guard_expr("x > 0"),
    );
    builder.add_arc(
        p0,
        t0,
        ArcDir::Input,
        1,
        unipn::UniversalArc::default().with_data(ArcDataSpec {
            guard: Some(BoolExpr::True),
            update: None,
            drop_vars: vec!["tmp".to_string()],
            havoc_vars: Vec::new(),
            arc_expr: Some("1'x".to_string()),
        }),
    );
    builder.add_update_output(
        t0,
        p1,
        1,
        BTreeMap::from([("x".to_string(), Expr::Lit(Val::int(0)))]),
    );

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("x".to_string(), HlnVal::int(5));
    store.domains.insert("x".to_string(), (0, 10));
    store.initial_tokens.insert(p0, vec![sample_token(0, 0)]);

    let model = builder.build_model().with_data_store(store);
    assert!(model.profiles.contains(ProfileFlag::Color));
    assert!(model.profiles.contains(ProfileFlag::Data));
    assert!(model.profiles.contains(ProfileFlag::Time));

    let (no_data, r_data) = model.forget_data();
    assert!(!no_data.profiles.contains(ProfileFlag::Data));
    assert!(no_data.profiles.contains(ProfileFlag::Color));
    assert!(no_data.net.transition(t0).unwrap().kind.data.is_none());
    assert!(!no_data.data_store.has_data());
    assert!(no_data.data_store.has_colored_tokens());
    assert!(no_data.net.place(p0).unwrap().kind.color_sort.is_some());
    assert!(
        no_data
            .net
            .arcs()
            .iter()
            .any(|a| a.kind.data.as_ref().and_then(|d| d.arc_expr.as_deref()) == Some("1'x"))
    );
    assert!(
        no_data
            .net
            .arcs()
            .iter()
            .all(|a| a.kind.data.as_ref().is_none_or(|d| !d.has_data()))
    );
    assert_eq!(r_data.entries.len(), 1);
    assert_eq!(r_data.entries[0].dropped_profile, Some(ProfileFlag::Data));

    let (no_color, r_color) = model.forget_color();
    assert!(!no_color.profiles.contains(ProfileFlag::Color));
    assert!(no_color.profiles.contains(ProfileFlag::Data));
    assert!(no_color.net.place(p0).unwrap().kind.color_sort.is_none());
    assert!(!no_color.data_store.has_colored_tokens());
    assert!(no_color.data_store.has_data());
    assert!(no_color.net.transition(t0).unwrap().kind.data.is_some());
    assert!(
        no_color
            .net
            .arcs()
            .iter()
            .all(|a| a.kind.data.as_ref().is_none_or(|d| !d.has_color()))
    );
    assert_eq!(r_color.entries.len(), 1);
    assert_eq!(r_color.entries[0].dropped_profile, Some(ProfileFlag::Color));

    let (lpn, r_lpn) = model.forget_to_lpn();
    assert!(lpn.profiles.is_lpn_subset());
    assert!(lpn.data_store.is_empty());
    assert!(lpn.net.transition(t0).unwrap().kind.timing.is_none());
    assert!(lpn.net.transition(t0).unwrap().kind.data.is_none());
    assert!(lpn.net.arcs().iter().all(|a| a.kind.data.is_none()));
    assert_eq!(r_lpn.entries.len(), 3); // Time, Data, Color (no duplicates)
    assert_eq!(lpn.degradations, r_lpn);
}

#[test]
fn dot_color_sort_is_not_colored_and_does_not_emit_spurious_color_degradation() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_colored_place("p0", "P0", 1, ColorSort::Dot);
    let t0 = builder.add_labeled_transition("t0", "step");
    builder.add_input(p0, t0, 1);

    let model = builder.build_model();
    assert!(!model.profiles.contains(ProfileFlag::Color));
    let (relaxed, report) = model.forget_color();
    assert!(report.is_exact());
    assert!(report.is_empty());
    assert!(relaxed.net.place(p0).unwrap().kind.color_sort.is_none());
}

#[test]
fn to_tpn_net_and_to_labeled_net_report_data_and_color_payloads_even_without_flags() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_colored_place("p0", "P0", 1, ColorSort::Bool);
    let t0 = builder.add_labeled_transition("t0", "step");
    builder.add_guarded_input(p0, t0, 1, BoolExpr::True);
    let mut model = builder.build_model();
    // Deliberately strip flags to verify projection inspects actual payloads.
    model.profiles = UnipnProfile::LPN;

    let (_, _, tpn_report) = model.to_tpn_net();
    assert!(
        tpn_report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Data))
    );
    assert!(
        tpn_report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Color))
    );

    let (_, _, labeled_report) = model.to_labeled_net();
    assert!(
        labeled_report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Data))
    );
    assert!(
        labeled_report
            .entries
            .iter()
            .any(|e| e.dropped_profile == Some(ProfileFlag::Color))
    );
}

#[test]
fn full_product_lattice_model_serde_json_round_trip() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_colored_place(
        "p0",
        "State",
        1,
        ColorSort::Enum(vec!["Idle".to_string(), "Busy".to_string()]),
    );
    let p1 = builder.add_bounded_place("p1", "Out", 0, 2, CapacityPolicy::Clamp);
    let (mut timing, _) = TimingSpec::from_distribution(Distribution::Immediate {
        weight: 1.5,
        priority: 3,
    })
    .unwrap();
    timing.policy = ClockPolicy::AgeMemory;
    let t0 = builder.add_timed_transition("t0", "run", timing);
    builder.net_mut().transitions[t0.index()].kind.data = Some(
        TransitionDataSpec::default()
            .with_guard_expr("flag == true")
            .with_update(BTreeMap::from([(
                "flag".to_string(),
                Expr::Lit(Val::bool(false)),
            )])),
    );
    builder.add_arc(
        p0,
        t0,
        ArcDir::Input,
        1,
        unipn::UniversalArc::default()
            .with_timing(ArcTiming::age(Interval::closed(0, 5)))
            .with_data(ArcDataSpec::arc_expr("1'Idle")),
    );
    builder.add_output(t0, p1, 1);

    let mut init_vars = BTreeMap::new();
    init_vars.insert("flag".to_string(), HlnVal::bool(true));
    let model = builder.build_model().with_data_store(DataStoreSpec {
        init_vars,
        domains: BTreeMap::new(),
        initial_tokens: BTreeMap::new(),
    });
    assert!(model.profiles.contains(ProfileFlag::Pt));
    assert!(model.profiles.contains(ProfileFlag::Labeled));
    assert!(model.profiles.contains(ProfileFlag::Priority));
    assert!(model.profiles.contains(ProfileFlag::Time));
    assert!(model.profiles.contains(ProfileFlag::ArcTime));
    assert!(model.profiles.contains(ProfileFlag::Stochastic));
    assert!(model.profiles.contains(ProfileFlag::Color));
    assert!(model.profiles.contains(ProfileFlag::Data));

    let json = serde_json::to_string_pretty(&model).unwrap();
    let decoded: UniversalModel = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, model);
}

#[test]
fn hln_var_name_collision_and_mid_execution_state_degradation() {
    let mut hb = HlnBuilder::new();
    let _v1 = hb.add_var(1, "x", HlnVal::int(10));
    let _v2 = hb.add_var(2, "x", HlnVal::int(20));
    let _v4 = hb.add_var(4, "var_3", HlnVal::int(40));
    let _ch = hb.add_channel(5, "ch", 2);
    let _mtx = hb.add_mutex(1, "mtx");

    let mut t_meta = HlnTransition::new(HlnTransitionKind::CondvarWaitEnter);
    t_meta.func_id = Some(3);
    t_meta.sid_idx = Some(7);
    t_meta.resource_id = Some(1);
    t_meta.condvar_id = Some(9);
    let t0 = hb.add_transition("t0", t_meta);

    let (hln, mut state) = hb.build();
    state.vars.insert(3, HlnVal::int(30));

    let clean = UniversalModel::from_hln(&hln, state.clone());
    assert!(clean.degradations.is_exact());
    assert_eq!(clean.data_store.init_vars.len(), 4);
    assert_eq!(clean.data_store.init_vars.get("x#1"), Some(&HlnVal::int(10)));
    assert_eq!(clean.data_store.init_vars.get("x#2"), Some(&HlnVal::int(20)));
    assert_eq!(clean.data_store.init_vars.get("var_3"), Some(&HlnVal::int(40)));
    assert_eq!(clean.data_store.init_vars.get("var#3"), Some(&HlnVal::int(30)));

    let meta = &clean.net.transition(t0).unwrap().kind.metadata;
    assert_eq!(meta.get("hln.func_id").map(String::as_str), Some("3"));
    assert_eq!(meta.get("hln.sid_idx").map(String::as_str), Some("7"));
    assert_eq!(meta.get("hln.resource_id").map(String::as_str), Some("1"));
    assert_eq!(meta.get("hln.condvar_id").map(String::as_str), Some("9"));

    // Mid-execution runtime state must report Incomplete degradation.
    state.mutexes.insert(1, Some(0));
    state.channels.entry(5).or_default().push_back(HlnVal::int(99));
    let mid = UniversalModel::from_hln(&hln, state);
    assert_eq!(mid.degradations.overall_kind(), ApproximationKind::Incomplete);
    assert_eq!(mid.degradations.entries[0].pass, "from_hln");
    assert!(mid.degradations.entries[0].detail.contains("owned mutexes"));
    assert!(
        mid.degradations.entries[0]
            .detail
            .contains("queued channel messages")
    );
}

#[test]
fn empty_arc_data_spec_tidied_without_spurious_degradation_and_sort_validation() {
    let mut builder = UniversalBuilder::new();
    let p0 = builder.add_labeled_place("p0", "P0", 1);
    let t0 = builder.add_labeled_transition("t0", "step");
    builder.add_arc(
        p0,
        t0,
        ArcDir::Input,
        1,
        unipn::UniversalArc::default().with_data(ArcDataSpec::default()),
    );

    let model = builder.build_model();
    assert!(!model.profiles.contains(ProfileFlag::Data));
    assert!(!model.profiles.contains(ProfileFlag::Color));

    let (no_data, r_data) = model.forget_data();
    assert!(r_data.is_exact());
    assert!(no_data.net.arcs().iter().all(|a| a.kind.data.is_none()));

    let (no_color, r_color) = model.forget_color();
    assert!(r_color.is_exact());
    assert!(no_color.net.arcs().iter().all(|a| a.kind.data.is_none()));

    assert!(!ColorSort::Int { domain: Some((5, 2)) }.is_valid());
    assert!(!ColorSort::Enum(vec![]).is_valid());
    assert!(ColorSort::Int { domain: Some((0, 5)) }.is_valid());

    let mut store = DataStoreSpec::new();
    store.domains.insert("ok".to_string(), (0, 10));
    assert!(store.has_valid_domains());
    store.domains.insert("bad".to_string(), (10, 0));
    assert!(!store.has_valid_domains());
}
