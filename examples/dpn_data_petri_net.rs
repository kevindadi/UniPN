//! Data Petri Net (DPN) with bounded variables, guards, and updates.
//!
//! Profile: `Pt | Labeled | Data`.
//! Demonstrates:
//! - Declaring `DataStoreSpec` initial bindings and integer `[lo, hi]` domains
//! - Attaching structured `BoolExpr` guards and simultaneous `VarUpdate`s
//! - Executing natively with `HigherOrderNetView` / `BuiltinHigherOrderBackend`
//! - Catching a guard-induced deadlock with an exact firing witness
//! - Contrasting exact DPN checking with `forget_data()` (`OverApprox`)
//!
//! Run with: `cargo run --example dpn_data_petri_net`.

use unipn::{
    AnalysisConfig, ApproximationKind, BackendVerdict, BoolExpr, BuiltinHigherOrderBackend, CmpOp,
    ControlSub, DataStoreSpec, DataVal, DomainOverflowPolicy, Expr, HigherOrderConfig, Op,
    PlaceRoleTag, PnBackend, ProfileFlag, QuerySpec, TransitionDataSpec, UniversalBuilder,
    UniversalPlace, UniversalTransition, VarUpdate,
};

fn main() {
    let mut b = UniversalBuilder::new();
    let active = b.add_marked_place(
        "active",
        UniversalPlace::labeled("Active").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        1,
    );
    let done = b.add_marked_place(
        "done",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );

    let mut inc_upd = VarUpdate::new();
    inc_upd.insert(
        "count".into(),
        Expr::BinOp {
            op: Op::Add,
            lhs: Box::new(Expr::var("count")),
            rhs: Box::new(Expr::const_int(1)),
        },
    );

    let t_inc = b.add_transition(
        "inc",
        UniversalTransition::labeled("inc").with_data(
            TransitionDataSpec::default()
                .with_guard(BoolExpr::Cmp {
                    op: CmpOp::Lt,
                    lhs: Box::new(Expr::var("count")),
                    rhs: Box::new(Expr::const_int(3)),
                })
                .with_update(inc_upd),
        ),
    );
    let t_finish = b.add_transition(
        "finish",
        UniversalTransition::labeled("finish").with_data(TransitionDataSpec::default().with_guard(
            BoolExpr::Cmp {
                op: CmpOp::Eq,
                lhs: Box::new(Expr::var("count")),
                rhs: Box::new(Expr::const_int(3)),
            },
        )),
    );

    b.add_input(active, t_inc, 1);
    b.add_output(t_inc, active, 1);
    b.add_input(active, t_finish, 1);
    b.add_output(t_finish, done, 1);

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("count".into(), DataVal::int(0));
    store.domains.insert("count".into(), (0, 3));
    let model = b.build_model().with_data_store(store);

    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Data));

    let ho_cfg = HigherOrderConfig {
        domain_policy: DomainOverflowPolicy::Reject,
        ..HigherOrderConfig::default()
    };
    let graph = model
        .explore_higher_order(&AnalysisConfig::default(), ho_cfg)
        .expect("DPN exploration");
    assert_eq!(graph.state_count(), 5);

    let backend = BuiltinHigherOrderBackend::new(AnalysisConfig::default(), ho_cfg);
    let ok_res = backend.verify(&model, &QuerySpec::DeadlockFreedom);
    assert_eq!(ok_res.verdict, BackendVerdict::Satisfied);
    assert!(ok_res.degradations.is_exact());

    // Requiring `count == 4` creates a guard-induced deadlock after 3 increments.
    let mut blocked_model = model.clone();
    blocked_model.net.transitions[t_finish.index()].kind.data = Some(
        TransitionDataSpec::default().with_guard(BoolExpr::Cmp {
            op: CmpOp::Eq,
            lhs: Box::new(Expr::var("count")),
            rhs: Box::new(Expr::const_int(4)),
        }),
    );
    let dl_res = backend.verify(&blocked_model, &QuerySpec::DeadlockFreedom);
    assert_eq!(dl_res.verdict, BackendVerdict::Violated);
    assert_eq!(dl_res.witness.len(), 3);
    assert!(dl_res.degradations.is_exact());

    // Dropping data guards yields an explicit OverApprox that misses the deadlock.
    let (untimed_no_data, deg) = blocked_model.forget_data();
    assert_eq!(deg.overall_kind(), ApproximationKind::OverApprox);
    assert!(!untimed_no_data.profiles.contains(ProfileFlag::Data));

    println!(
        "dpn_data_petri_net: profile={:?}, states={}, ok_verdict={:?}, blocked_verdict={:?} (witness_len={}), forget_data={:?}",
        model.profiles.flags(),
        graph.state_count(),
        ok_res.verdict,
        dl_res.verdict,
        dl_res.witness.len(),
        deg.overall_kind()
    );
}
