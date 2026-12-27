//! Colored / Numeric-Token Petri Net (CPN) with binding and arithmetic arcs.
//!
//! Profile: `Pt | ExtendedArcs | Labeled | Color | Data`.
//! Demonstrates:
//! - `ColorSort::Int` places initialized with `TokenBag<DataVal>` multisets
//! - `InputArcTerm::bind` on `Input` and `Read` arcs plus arithmetic `TokenOutputTerm`
//! - `Broadcast` moving computed numeric token bags intact into the terminal place
//! - Running generic `check_ctl` and `check_ltl` directly on `HigherOrderState` graphs
//!
//! Run with: `cargo run --example cpn_numeric_tokens`.

use unipn::{
    AnalysisConfig, ArcDataSpec, ArcDir, BoolExpr, CmpOp, ColorSort, ControlSub, CtlFormula,
    DataVal, Expr, HigherOrderConfig, InputArcTerm, LtlFormula, Op, PlaceRoleTag, ProfileFlag,
    TokenBag, TokenOutputTerm, TransitionDataSpec, UniversalArc, UniversalBuilder, UniversalPlace,
    UniversalTransition, check_ctl, check_ltl,
};

fn main() {
    let mut b = UniversalBuilder::new();

    let p_a = b.add_bag_place(
        "p_a",
        UniversalPlace::labeled("InputA")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int {
                domain: Some((0, 10)),
            }),
        TokenBag::from_tokens([DataVal::int(2), DataVal::int(5)]),
    );
    let p_b = b.add_bag_place(
        "p_b",
        UniversalPlace::labeled("FactorB")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int {
                domain: Some((0, 10)),
            }),
        TokenBag::singleton(DataVal::int(3)),
    );
    let p_sum = b.add_marked_place(
        "p_sum",
        UniversalPlace::labeled("Sum")
            .with_role(PlaceRoleTag::Control(ControlSub::BasicBlock))
            .with_color_sort(ColorSort::Int {
                domain: Some((0, 20)),
            }),
        0,
    );
    let p_done = b.add_marked_place(
        "p_done",
        UniversalPlace::labeled("Done").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );

    let t_add = b.add_transition(
        "add",
        UniversalTransition::labeled("add").with_data(TransitionDataSpec::default().with_guard(
            BoolExpr::Cmp {
                op: CmpOp::Gt,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::const_int(1)),
            },
        )),
    );
    b.add_arc(
        p_a,
        t_add,
        ArcDir::Input,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("x")],
            ..Default::default()
        }),
    );
    b.add_arc(
        p_b,
        t_add,
        ArcDir::Read,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::bind("y")],
            ..Default::default()
        }),
    );
    b.add_arc(
        p_sum,
        t_add,
        ArcDir::Output,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            output_terms: vec![TokenOutputTerm::single(Expr::BinOp {
                op: Op::Add,
                lhs: Box::new(Expr::var("x")),
                rhs: Box::new(Expr::var("y")),
            })],
            ..Default::default()
        }),
    );

    let t_flush = b.add_labeled_transition("flush", "flush");
    b.add_broadcast(p_sum, t_flush, p_done);
    b.add_arc(
        p_sum,
        t_flush,
        ArcDir::Read,
        1,
        UniversalArc::default().with_data(ArcDataSpec {
            input_patterns: vec![InputArcTerm::wildcard(Expr::const_int(1))],
            ..Default::default()
        }),
    );

    let model = b.build_model();
    assert_eq!(model.validate(), Ok(()));
    assert!(model.profiles.contains(ProfileFlag::Color));
    assert!(model.profiles.contains(ProfileFlag::Data));
    assert!(model.profiles.contains(ProfileFlag::ExtendedArcs));

    let graph = model
        .explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())
        .expect("CPN exploration");

    let fired = graph.fired_actions();
    assert!(
        fired
            .iter()
            .any(|m| m.binding.get("x") == Some(&DataVal::int(2)))
    );
    assert!(
        fired
            .iter()
            .any(|m| m.binding.get("x") == Some(&DataVal::int(5)))
    );
    assert!(graph.states.iter().any(|s| {
        s.marking[p_done].contains(&DataVal::int(5), 1)
            && s.marking[p_done].contains(&DataVal::int(8), 1)
    }));

    let ctl = check_ctl(
        &graph,
        &CtlFormula::Ef {
            arg: Box::new(CtlFormula::Atom { atom: 8i64 }),
        },
        |s, target| s.marking[p_sum].contains(&DataVal::int(*target), 1),
        |v| format!("sum_has_{v}"),
    );
    assert!(ctl.satisfied);

    let ltl = check_ltl(
        &graph,
        &LtlFormula::Eventually {
            arg: Box::new(LtlFormula::Atom { atom: 5i64 }),
        },
        &[],
        |s, target| s.marking[p_sum].contains(&DataVal::int(*target), 1),
        |v| format!("sum_has_{v}"),
    );
    assert!(ltl.satisfied);

    println!(
        "cpn_numeric_tokens: profile={:?}, states={}, fired_modes={}, ctl_ef_sum_8={}, ltl_f_sum_5={}",
        model.profiles.flags(),
        graph.state_count(),
        fired.len(),
        ctl.satisfied,
        ltl.satisfied
    );
}
