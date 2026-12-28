//! Demonstrates two bespoke non-universal schemas defined directly via UniPN's
//! Layer 0 abstractions:
//! 1. A labeled verification schema (`LabeledSchema<MyPlace, MyOp, (), PlaceMeta>`)
//!    with extensible user-owned place/transition enums and source-span metadata.
//! 2. A guarded stateful schema (`GuardedSchema<MyGuard, MyUpdate>`) executed via
//!    `StatefulNet<'_, _, MyVars>`.
//!
//! Run with: `cargo run --no-default-features --example custom_labeled_guarded_schema`

use std::convert::Infallible;

use serde::{Deserialize, Serialize};
use unipn::{
    AnalysisConfig, CtlFormula, GuardPredicate, GuardedSchema, LabeledSchema, Marking, NetBuilder,
    NoFairnessAttribution, ObligationSpec, State, StateUpdater, StatefulNet, check_net_refinement,
    check_obligations, explore, find_deadlocks,
};
use unipn::analysis::labels::{PlaceLabeling, states_where, unfired_labels_in};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum MyCtrl {
    #[default]
    BasicBlock,
    FunctionStart,
    FunctionEnd,
    InterruptHandler,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum MyPlace {
    Control(MyCtrl),
    Resource,
}

impl Default for MyPlace {
    fn default() -> Self {
        Self::Control(MyCtrl::BasicBlock)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum MyOp {
    #[default]
    Step,
    Acquire,
    Release,
    WaitEvent,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct PlaceMeta {
    span: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CounterRange {
    min: i32,
    max: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Vars {
    counter: i32,
}

impl GuardPredicate<State<Vars, usize>> for CounterRange {
    type Output = bool;

    fn evaluate(&self, ctx: &State<Vars, usize>) -> bool {
        ctx.extra.counter >= self.min && ctx.extra.counter <= self.max
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct AddCounter(i32);

impl StateUpdater<State<Vars, usize>> for AddCounter {
    type Error = Infallible;

    fn apply(&self, ctx: &mut State<Vars, usize>) -> Result<(), Infallible> {
        ctx.extra.counter += self.0;
        Ok(())
    }
}

fn main() {
    // Part 1: Labeled Petri net with extensible domain enums (zero overhead for timing/guards).
    type LabeledBugNet = LabeledSchema<MyPlace, MyOp, (), PlaceMeta>;
    let mut lb: NetBuilder<LabeledBugNet> = NetBuilder::new();
    let p_start = lb.add_marked_place_with(
        "start",
        MyPlace::Control(MyCtrl::FunctionStart),
        (),
        PlaceMeta {
            span: "main.rs:1".into(),
        },
        1,
    );
    let p_crit = lb.add_marked_place_with(
        "crit",
        MyPlace::Control(MyCtrl::BasicBlock),
        (),
        PlaceMeta {
            span: "main.rs:4".into(),
        },
        0,
    );
    let p_isr = lb.add_marked_place_with(
        "isr",
        MyPlace::Control(MyCtrl::InterruptHandler),
        (),
        PlaceMeta {
            span: "main.rs:9".into(),
        },
        0,
    );
    let p_lock = lb.add_marked_place_with(
        "lock",
        MyPlace::Resource,
        (),
        PlaceMeta {
            span: "main.rs:2".into(),
        },
        1,
    );
    let p_end = lb.add_marked_place_with(
        "end",
        MyPlace::Control(MyCtrl::FunctionEnd),
        (),
        PlaceMeta {
            span: "main.rs:12".into(),
        },
        0,
    );

    let t_acq = lb.add_transition_with("acq", MyOp::Acquire, (), (), (), (), ());
    let t_rel = lb.add_transition_with("rel", MyOp::Release, (), (), (), (), ());
    let t_dead_wait = lb.add_transition_with("wait", MyOp::WaitEvent, (), (), (), (), ());

    lb.add_input(p_start, t_acq, 1);
    lb.add_input(p_lock, t_acq, 1);
    lb.add_output(t_acq, p_crit, 1);
    lb.add_input(p_crit, t_rel, 1);
    lb.add_output(t_rel, p_lock, 1);
    lb.add_output(t_rel, p_end, 1);
    lb.add_input(p_isr, t_dead_wait, 1);
    lb.add_output(t_dead_wait, p_end, 1);

    let (lnet, lstate) = lb.build();
    let lgraph = explore(&lnet, lstate.marking, &AnalysisConfig::default());

    // Caller supplies its own domain-specific terminal condition (FunctionEnd is normal exit).
    let is_stuck = |m: &Marking| {
        m.iter_nonzero().any(|(pid, _)| {
            !matches!(
                lnet.place(pid).map(|p| p.label),
                Some(MyPlace::Resource | MyPlace::Control(MyCtrl::FunctionEnd))
            )
        })
    };
    assert!(find_deadlocks(&lgraph, is_stuck).is_empty());

    let labeling = PlaceLabeling::new(&lnet, |p| Some(p.label));
    assert_eq!(labeling.count(&lgraph.states[1]).get(&MyPlace::Control(MyCtrl::BasicBlock)), 1);
    let crit_states = states_where(
        &lnet,
        &lgraph,
        |p| Some(p.label),
        |c| c.get(&MyPlace::Control(MyCtrl::BasicBlock)) > 0,
    );
    assert_eq!(crit_states, vec![1]);

    let dead_ops = unfired_labels_in(&lnet, &lgraph, |t| Some(t.label));
    assert_eq!(dead_ops.len(), 1);
    assert_eq!(dead_ops[0].0, MyOp::WaitEvent);

    let report = check_obligations(
        &lgraph,
        &[ObligationSpec::Ctl {
            kind: "lock_restored_at_end",
            label: "AG(end -> lock_free)".into(),
            formula: CtlFormula::Ag {
                arg: Box::new(CtlFormula::Implies {
                    lhs: Box::new(CtlFormula::Atom { atom: "end" }),
                    rhs: Box::new(CtlFormula::Atom { atom: "lock_free" }),
                }),
            },
        }],
        |m, atom| match *atom {
            "end" => m.tokens(p_end) == 1,
            "lock_free" => m.tokens(p_lock) == 1,
            _ => false,
        },
        |a| (*a).to_string(),
        &NoFairnessAttribution,
    );
    assert!(report.ok);

    let refl = check_net_refinement(
        &lgraph,
        &lgraph,
        |t| Some(lnet.transitions[t.index()].label),
        |t| Some(lnet.transitions[t.index()].label),
        is_stuck,
        is_stuck,
        |_| false,
        |_| false,
    );
    assert!(refl.simulated);

    // Part 2: Guarded stateful net with custom GuardPredicate + StateUpdater.
    type MyGuarded = GuardedSchema<CounterRange, AddCounter>;
    let mut gb: NetBuilder<MyGuarded, Vars> = NetBuilder::new();
    let g0 = gb.add_marked_place("g0", 1);
    let g1 = gb.add_marked_place("g1", 0);
    let t_inc = gb.add_transition_with(
        "inc",
        (),
        (),
        (),
        CounterRange { min: 0, max: 1 },
        AddCounter(2),
        (),
    );
    let t_finish = gb.add_transition_with(
        "finish",
        (),
        (),
        (),
        CounterRange { min: 2, max: 10 },
        AddCounter(0),
        (),
    );
    gb.add_input(g0, t_inc, 1);
    gb.add_output(t_inc, g0, 1);
    gb.add_input(g0, t_finish, 1);
    gb.add_output(t_finish, g1, 1);
    gb.extra_mut().counter = 0;

    let (gnet, gstate) = gb.build();
    let ggraph = explore(&StatefulNet::new(&gnet), gstate, &AnalysisConfig::default());
    assert!(!ggraph.truncated);
    assert_eq!(ggraph.state_count(), 3);
    assert!(ggraph.states.iter().any(|s| s.marking.tokens(g1) == 1 && s.extra.counter == 2));

    println!(
        "custom_labeled_guarded_schema OK: labeled_states={}, guarded_states={}",
        lgraph.state_count(),
        ggraph.state_count()
    );
}
