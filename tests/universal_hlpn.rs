use std::collections::BTreeMap;

use unipn::net::ArcDir;
use unipn::{
    ApproximationKind, ArcDataSpec, BoolExpr, CmpOp, ColorSort, DataStoreSpec, DataVal, Expr, Op,
    ProfileFlag, TokenBag, TransitionDataSpec, UniversalBuilder, UniversalModel, UniversalPlace,
    Val,
};

#[test]
fn color_and_data_profiles_forget_orthogonally() {
    let mut b = UniversalBuilder::new();
    let p0 = b.add_bag_place(
        "p0",
        UniversalPlace::labeled("P0").with_color_sort(ColorSort::Int { domain: Some((0, 5)) }),
        TokenBag::singleton(DataVal::int(1)),
    );
    let p1 = b.add_labeled_place("p1", "P1", 0);
    let t0 = b.add_labeled_transition("t0", "step");

    let guard = BoolExpr::Cmp {
        op: CmpOp::Lt,
        lhs: Box::new(Expr::Ref("x".to_string())),
        rhs: Box::new(Expr::Lit(Val::int(5))),
    };
    let update = BTreeMap::from([(
        "x".to_string(),
        Expr::BinOp {
            op: Op::Add,
            lhs: Box::new(Expr::Ref("x".to_string())),
            rhs: Box::new(Expr::Lit(Val::int(1))),
        },
    )]);
    b.add_guarded_input(p0, t0, 1, guard.clone());
    b.add_update_output(t0, p1, 1, update);
    b.add_colored_arc(p0, t0, ArcDir::Read, 1, "x'");

    let mut store = DataStoreSpec::new();
    store.init_vars.insert("x".to_string(), DataVal::int(0));
    store.domains.insert("x".to_string(), (0, 5));
    assert!(store.has_valid_domains());

    let mut model = b.build_model().with_data_store(store);
    model.net.transitions[t0.index()].kind.data = Some(
        TransitionDataSpec::default()
            .with_guard(guard)
            .with_guard_expr("x < 5"),
    );

    assert!(model.profiles.contains(ProfileFlag::Color));
    assert!(model.profiles.contains(ProfileFlag::Data));

    // Forget data only: color sort, arc_expr, and colored tokens survive.
    let (color_only, data_deg) = model.forget_data();
    assert_eq!(data_deg.overall_kind(), ApproximationKind::OverApprox);
    assert!(!color_only.profiles.contains(ProfileFlag::Data));
    assert!(color_only.profiles.contains(ProfileFlag::Color));
    assert!(color_only.data_store.init_vars.is_empty());
    assert!(color_only.initial.0[p0.index()].has_colored_tokens());
    assert!(color_only.net.transitions[t0.index()].kind.data.is_none());
    assert!(
        color_only
            .net
            .arcs()
            .iter()
            .any(|a| a.kind.data.as_ref().is_some_and(ArcDataSpec::has_color))
    );

    // Forget color only: data guards, updates, and init_vars survive.
    // The opaque `arc_expr` ("x'") has no structured multiplicity, so this records Incomplete.
    let (data_only, color_deg) = model.forget_color();
    assert_eq!(color_deg.overall_kind(), ApproximationKind::Incomplete);
    assert!(!data_only.profiles.contains(ProfileFlag::Color));
    assert!(data_only.profiles.contains(ProfileFlag::Data));
    assert!(data_only.data_store.has_data());
    assert!(!data_only.initial.0[p0.index()].has_colored_tokens());
    assert!(data_only.net.place(p0).unwrap().kind.color_sort.is_none());

    // Forget to LPN drops both (carries Incomplete from the opaque arc_expr).
    let (lpn, lpn_deg) = model.forget_to_lpn();
    assert!(lpn.profiles.is_lpn_subset());
    assert!(lpn.data_store.is_empty());
    assert_eq!(lpn_deg.overall_kind(), ApproximationKind::Incomplete);

    let json = serde_json::to_string(&model).unwrap();
    let decoded: UniversalModel = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, model);
}

#[test]
fn data_val_and_color_sort_validation_helpers() {
    let val = DataVal::int(42);
    assert_eq!(val.as_int(), Some(42));
    assert_eq!(DataVal::from_scalar_val(&val.to_scalar_val()), val);
    assert_eq!(DataVal::Array(vec![DataVal::bool(true)]).to_scalar_val(), Val::Unknown);

    assert!(ColorSort::Int { domain: Some((0, 3)) }.is_valid());
    assert!(!ColorSort::Int { domain: Some((5, 2)) }.is_valid());
    assert!(ColorSort::Enum(vec!["A".to_string()]).is_valid());
    assert!(!ColorSort::Enum(Vec::new()).is_valid());
}

#[test]
fn float_eq_hash_canonicalization_and_kleene_cmp_duality() {
    use std::collections::HashSet;
    use unipn::{ConcreteVal, GuardResult, eval_expr, eval_guard};

    // -0.0 and +0.0 must be equal and share the same Hash; NaN must be reflexive.
    let neg_zero = ConcreteVal::Float(-0.0);
    let pos_zero = ConcreteVal::Float(0.0);
    let nan = ConcreteVal::Float(f64::NAN);
    assert_eq!(neg_zero, pos_zero);
    assert_eq!(nan, nan);
    let mut set = HashSet::new();
    set.insert(neg_zero);
    assert!(set.contains(&pos_zero));
    set.insert(nan.clone());
    assert!(set.contains(&nan));
    assert_eq!(DataVal::float(-0.0), DataVal::float(0.0));

    // Division/modulo producing non-finite float values must yield Val::Unknown.
    let empty = BTreeMap::new();
    let div_zero = Expr::BinOp {
        op: Op::Div,
        lhs: Box::new(Expr::Lit(Val::float(1.0))),
        rhs: Box::new(Expr::Lit(Val::float(0.0))),
    };
    let mod_zero = Expr::BinOp {
        op: Op::Mod,
        lhs: Box::new(Expr::Lit(Val::float(1.0))),
        rhs: Box::new(Expr::Lit(Val::float(0.0))),
    };
    assert_eq!(eval_expr(&div_zero, &empty), Val::Unknown);
    assert_eq!(eval_expr(&mod_zero, &empty), Val::Unknown);

    // Mismatched concrete types and unordered comparisons must return Unknown
    // so Ne and Not(Eq) stay dual.
    let ne_mismatch = BoolExpr::Cmp {
        op: CmpOp::Ne,
        lhs: Box::new(Expr::Lit(Val::int(1))),
        rhs: Box::new(Expr::Lit(Val::bool(true))),
    };
    let not_eq_mismatch = BoolExpr::Not(Box::new(BoolExpr::Cmp {
        op: CmpOp::Eq,
        lhs: Box::new(Expr::Lit(Val::int(1))),
        rhs: Box::new(Expr::Lit(Val::bool(true))),
    }));
    assert_eq!(eval_guard(&ne_mismatch, &empty), GuardResult::Unknown);
    assert_eq!(eval_guard(&not_eq_mismatch, &empty), GuardResult::Unknown);

    let bool_lt = BoolExpr::Cmp {
        op: CmpOp::Lt,
        lhs: Box::new(Expr::Lit(Val::bool(false))),
        rhs: Box::new(Expr::Lit(Val::bool(true))),
    };
    assert_eq!(eval_guard(&bool_lt, &empty), GuardResult::Unknown);
    assert_eq!(
        eval_guard(&BoolExpr::Not(Box::new(bool_lt)), &empty),
        GuardResult::Unknown
    );
}

#[test]
fn forget_color_folds_static_multiplicities_and_marks_dynamic_incomplete() {
    use unipn::InputArcTerm;

    // Colored term with static multiplicity 3 folds cleanly into arc.weight -> OverApprox.
    let mut sb = UniversalBuilder::new();
    let sp0 = sb.add_labeled_place("sp0", "SP0", 3);
    let sp1 = sb.add_labeled_place("sp1", "SP1", 0);
    let st = sb.add_labeled_transition("st", "st");
    sb.add_arc(
        sp0,
        st,
        ArcDir::Input,
        1,
        unipn::UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm {
                pattern: unipn::TokenPattern::Exact(DataVal::int(1)),
                multiplicity: Expr::const_int(3),
            }],
            ..Default::default()
        }),
    );
    sb.add_output(st, sp1, 1);
    let (s_out, s_deg) = sb.build_model().forget_color();
    assert_eq!(s_out.net.arcs()[0].weight, 3);
    assert_eq!(s_deg.overall_kind(), ApproximationKind::OverApprox);

    // Dynamic multiplicity cannot be folded -> Incomplete.
    let mut db = UniversalBuilder::new();
    let dp0 = db.add_labeled_place("dp0", "DP0", 3);
    let dt = db.add_labeled_transition("dt", "dt");
    db.add_arc(
        dp0,
        dt,
        ArcDir::Input,
        1,
        unipn::UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::wildcard(Expr::var("k"))],
            ..Default::default()
        }),
    );
    let (_, d_deg) = db.build_model().forget_color();
    assert_eq!(d_deg.overall_kind(), ApproximationKind::Incomplete);
}
