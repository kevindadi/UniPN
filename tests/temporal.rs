//! Integration tests for CTL and LTL model checking (`unipn::analysis::temporal`).

use unipn::{ControlSub, PlaceRoleTag, UniversalBuilder, UniversalPlace};
use unipn::analysis::temporal::{
    CtlFormula, FairnessConstraint, LtlFormula, check_ctl, check_ctl_graph, check_ltl,
    check_ltl_graph, explain_ctl, explain_ltl,
};
use unipn::analysis::{AnalysisConfig, explore};

fn ctl_atom(s: &str) -> CtlFormula<String> {
    CtlFormula::Atom { atom: s.to_owned() }
}

fn ltl_atom(s: &str) -> LtlFormula<String> {
    LtlFormula::Atom { atom: s.to_owned() }
}

// ──────────────────── Serde Round-Trips ────────────────────

#[test]
fn temporal_formulas_and_fairness_serde_roundtrip() {
    let ctl = CtlFormula::Ag {
        arg: Box::new(CtlFormula::Implies {
            lhs: Box::new(ctl_atom("req")),
            rhs: Box::new(CtlFormula::Af {
                arg: Box::new(ctl_atom("grant")),
            }),
        }),
    };
    let json = serde_json::to_string(&ctl).unwrap();
    assert!(json.contains(r#""op":"ag""#));
    assert!(json.contains(r#""op":"implies""#));
    assert!(json.contains(r#""op":"af""#));
    let decoded: CtlFormula<String> = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, ctl);

    let ltl = LtlFormula::Always {
        arg: Box::new(LtlFormula::Implies {
            lhs: Box::new(ltl_atom("req")),
            rhs: Box::new(LtlFormula::Until {
                lhs: Box::new(ltl_atom("waiting")),
                rhs: Box::new(ltl_atom("grant")),
            }),
        }),
    };
    let ltl_json = serde_json::to_string(&ltl).unwrap();
    assert!(ltl_json.contains(r#""op":"always""#));
    assert!(ltl_json.contains(r#""op":"until""#));
    let ltl_decoded: LtlFormula<String> = serde_json::from_str(&ltl_json).unwrap();
    assert_eq!(ltl_decoded, ltl);

    let fairness = vec![
        FairnessConstraint::Justice {
            atom: "sched".to_owned(),
        },
        FairnessConstraint::Compassion {
            enabled: "can_run".to_owned(),
            taken: "ran".to_owned(),
        },
    ];
    let f_json = serde_json::to_string(&fairness).unwrap();
    assert!(f_json.contains(r#""kind":"justice""#));
    assert!(f_json.contains(r#""kind":"compassion""#));
    let f_decoded: Vec<FairnessConstraint<String>> = serde_json::from_str(&f_json).unwrap();
    assert_eq!(f_decoded, fairness);
}

// ──────────────────── CTL Operators & Edge Cases ────────────────────

#[test]
fn ctl_all_operators_and_sink_stutter() {
    // Graph:
    //   0 (init, p) --10--> 1 (p, q) --11--> 2 (done) [sink]
    //   0 (init, p) --12--> 3 (p)    --13--> 3 (p)    [self-loop]
    let edges = [(0, 1, 10), (1, 2, 11), (0, 3, 12), (3, 3, 13)];
    let eval = |s: usize, a: &String| {
        matches!(
            (s, a.as_str()),
            (0, "init") | (0 | 1 | 3, "p") | (1, "q") | (2, "done")
        )
    };
    let fmt = |a: &String| a.clone();

    // True / False / Atom / Not / And / Or / Implies
    assert!(check_ctl_graph(4, 0, &edges, &CtlFormula::True, eval, fmt).satisfied);
    assert!(!check_ctl_graph(4, 0, &edges, &CtlFormula::False, eval, fmt).satisfied);
    assert!(check_ctl_graph(4, 0, &edges, &ctl_atom("init"), eval, fmt).satisfied);
    assert!(
        check_ctl_graph(
            4,
            0,
            &edges,
            &CtlFormula::Not {
                arg: Box::new(ctl_atom("done"))
            },
            eval,
            fmt
        )
        .satisfied
    );

    // EX q holds at 0 (via 0 -> 1); AX q fails at 0 (via 0 -> 3) with 1-step counterexample.
    let ex_q = check_ctl_graph(
        4,
        0,
        &edges,
        &CtlFormula::Ex {
            arg: Box::new(ctl_atom("q")),
        },
        eval,
        fmt,
    );
    assert!(ex_q.satisfied);
    assert_eq!(ex_q.trace.as_ref().unwrap().prefix_states, vec![0, 1]);

    let ax_q = check_ctl_graph(
        4,
        0,
        &edges,
        &CtlFormula::Ax {
            arg: Box::new(ctl_atom("q")),
        },
        eval,
        fmt,
    );
    assert!(!ax_q.satisfied);
    let ax_trace = ax_q.trace.unwrap();
    assert_eq!(ax_trace.prefix_states, vec![0, 3]);
    assert_eq!(ax_trace.prefix_edges, vec![12]);

    // AX p holds at 0 (both 1 and 3 satisfy p).
    assert!(
        check_ctl_graph(
            4,
            0,
            &edges,
            &CtlFormula::Ax {
                arg: Box::new(ctl_atom("p")),
            },
            eval,
            fmt
        )
        .satisfied
    );

    // EF done holds at 0 (witness 0 -> 1 -> 2), AF done fails at 0 (lasso 0 -> 3 -> 3).
    let ef_done = check_ctl_graph(
        4,
        0,
        &edges,
        &CtlFormula::Ef {
            arg: Box::new(ctl_atom("done")),
        },
        eval,
        fmt,
    );
    assert!(ef_done.satisfied);
    let w = ef_done.trace.unwrap();
    assert_eq!(w.prefix_states, vec![0, 1, 2]);
    assert_eq!(w.prefix_edges, vec![10, 11]);

    let af_done = check_ctl_graph(
        4,
        0,
        &edges,
        &CtlFormula::Af {
            arg: Box::new(ctl_atom("done")),
        },
        eval,
        fmt,
    );
    assert!(!af_done.satisfied);
    let af_cex = af_done.trace.unwrap();
    assert_eq!(af_cex.prefix_states, vec![0, 3]);
    assert_eq!(af_cex.prefix_edges, vec![12]);
    assert_eq!(af_cex.cycle_states, vec![3]);
    assert_eq!(af_cex.cycle_edges, vec![13]);

    // EG p holds at 0 (0 -> 3 -> 3 -> ...); AG p fails at 0 (0 -> 1 -> 2).
    assert!(
        check_ctl_graph(
            4,
            0,
            &edges,
            &CtlFormula::Eg {
                arg: Box::new(ctl_atom("p")),
            },
            eval,
            fmt
        )
        .satisfied
    );
    let ag_p = check_ctl_graph(
        4,
        0,
        &edges,
        &CtlFormula::Ag {
            arg: Box::new(ctl_atom("p")),
        },
        eval,
        fmt,
    );
    assert!(!ag_p.satisfied);
    assert_eq!(ag_p.trace.as_ref().unwrap().prefix_states, vec![0, 1, 2]);
    assert_eq!(ag_p.trace.as_ref().unwrap().prefix_edges, vec![10, 11]);

    // Sink state 2 stutters forever: AG(done -> AG done) and AG(done -> AX done) hold.
    let sink_stutter = CtlFormula::Ag {
        arg: Box::new(CtlFormula::Implies {
            lhs: Box::new(ctl_atom("done")),
            rhs: Box::new(CtlFormula::And {
                args: vec![
                    CtlFormula::Ag {
                        arg: Box::new(ctl_atom("done")),
                    },
                    CtlFormula::Ax {
                        arg: Box::new(ctl_atom("done")),
                    },
                ],
            }),
        }),
    };
    let res = check_ctl_graph(4, 0, &edges, &sink_stutter, eval, fmt);
    assert!(res.satisfied);
    assert!(!res.vacuous);

    // EU(p, done) holds (0 -> 1 -> 2); AU(p, done) fails (loop at 3 stays in p & !done).
    let eu = check_ctl_graph(
        4,
        0,
        &edges,
        &CtlFormula::Eu {
            lhs: Box::new(ctl_atom("p")),
            rhs: Box::new(ctl_atom("done")),
        },
        eval,
        fmt,
    );
    assert!(eu.satisfied);
    assert_eq!(eu.trace.unwrap().prefix_states, vec![0, 1, 2]);

    let au = check_ctl_graph(
        4,
        0,
        &edges,
        &CtlFormula::Au {
            lhs: Box::new(ctl_atom("p")),
            rhs: Box::new(ctl_atom("done")),
        },
        eval,
        fmt,
    );
    assert!(!au.satisfied);
    let au_cex = au.trace.unwrap();
    assert_eq!(au_cex.cycle_states, vec![3]);
    assert_eq!(au_cex.cycle_edges, vec![13]);
}

#[test]
fn ctl_parallel_edges_do_not_break_af_or_au() {
    // Two parallel edges 0 -> 1 (tags 1 and 2); 1 is a sink with `done`.
    let edges = [(0, 1, 1), (0, 1, 2)];
    let eval = |s: usize, a: &String| s == 1 && a == "done" || s == 0 && a == "ready";
    let fmt = |a: &String| a.clone();

    assert!(
        check_ctl_graph(
            2,
            0,
            &edges,
            &CtlFormula::Af {
                arg: Box::new(ctl_atom("done"))
            },
            eval,
            fmt
        )
        .satisfied
    );
    assert!(
        check_ctl_graph(
            2,
            0,
            &edges,
            &CtlFormula::Au {
                lhs: Box::new(ctl_atom("ready")),
                rhs: Box::new(ctl_atom("done")),
            },
            eval,
            fmt
        )
        .satisfied
    );
}

#[test]
fn ctl_non_vacuity_detection() {
    // 0 (a) -> 1 (b) [sink]. `never` holds in 0 states.
    let edges = [(0, 1, 100)];
    let eval = |s: usize, a: &String| (s == 0 && a == "a") || (s == 1 && a == "b");
    let fmt = |a: &String| a.clone();

    let vacuous_prop = CtlFormula::Ag {
        arg: Box::new(CtlFormula::Implies {
            lhs: Box::new(ctl_atom("never")),
            rhs: Box::new(ctl_atom("b")),
        }),
    };
    let res = check_ctl_graph(2, 0, &edges, &vacuous_prop, eval, fmt);
    assert!(res.satisfied);
    assert!(res.vacuous);
    assert_eq!(res.vacuous_antecedents, vec!["never".to_owned()]);

    let real_prop = CtlFormula::Ag {
        arg: Box::new(CtlFormula::Implies {
            lhs: Box::new(ctl_atom("a")),
            rhs: Box::new(CtlFormula::Af {
                arg: Box::new(ctl_atom("b")),
            }),
        }),
    };
    let res2 = check_ctl_graph(2, 0, &edges, &real_prop, eval, fmt);
    assert!(res2.satisfied);
    assert!(!res2.vacuous);
    assert!(res2.vacuous_antecedents.is_empty());
}

// ──────────────────── LTL Model Checker & Fairness ────────────────────

#[test]
fn ltl_safety_liveness_next_until_release_and_sink_stutter() {
    // Linear terminating path: 0 (start, p) --1--> 1 (mid, p) --2--> 2 (done, q) [sink]
    let edges = [(0, 1, 1), (1, 2, 2)];
    let eval = |s: usize, a: &String| {
        matches!(
            (s, a.as_str()),
            (0, "start") | (0 | 1, "p") | (1, "mid") | (2, "done") | (2, "q")
        )
    };
    let fmt = |a: &String| a.clone();

    // X mid & X X done
    let next_chain = LtlFormula::And {
        args: vec![
            LtlFormula::Next {
                arg: Box::new(ltl_atom("mid")),
            },
            LtlFormula::Next {
                arg: Box::new(LtlFormula::Next {
                    arg: Box::new(ltl_atom("done")),
                }),
            },
        ],
    };
    assert!(check_ltl_graph(3, 0, &edges, &next_chain, &[], eval, fmt).satisfied);

    // p U done
    let until = LtlFormula::Until {
        lhs: Box::new(ltl_atom("p")),
        rhs: Box::new(ltl_atom("done")),
    };
    assert!(check_ltl_graph(3, 0, &edges, &until, &[], eval, fmt).satisfied);

    // done R (p | q) — holds forever and is also released at state 2.
    let release = LtlFormula::Release {
        lhs: Box::new(ltl_atom("done")),
        rhs: Box::new(LtlFormula::Or {
            args: vec![ltl_atom("p"), ltl_atom("q")],
        }),
    };
    assert!(check_ltl_graph(3, 0, &edges, &release, &[], eval, fmt).satisfied);

    // FG done holds because state 2 is a sink with implicit stutter self-loop.
    let fg_done = LtlFormula::Eventually {
        arg: Box::new(LtlFormula::Always {
            arg: Box::new(ltl_atom("done")),
        }),
    };
    assert!(check_ltl_graph(3, 0, &edges, &fg_done, &[], eval, fmt).satisfied);

    // G !done fails with lasso prefix [0, 1, 2], edges [1, 2], sink stutter cycle [2], cycle_edges [].
    let g_not_done = LtlFormula::Always {
        arg: Box::new(LtlFormula::Not {
            arg: Box::new(ltl_atom("done")),
        }),
    };
    let res = check_ltl_graph(3, 0, &edges, &g_not_done, &[], eval, fmt);
    assert!(!res.satisfied);
    let trace = res.trace.unwrap();
    assert_eq!(trace.prefix_states, vec![0, 1, 2]);
    assert_eq!(trace.prefix_edges, vec![1, 2]);
    assert_eq!(trace.cycle_states, vec![2]);
    assert!(trace.cycle_edges.is_empty());
}

#[test]
fn ltl_response_counterexample_lasso_and_justice_fairness() {
    // 0 (req) --10--> 1 (spin) --11--> 0 (req)
    // 0 (req) --12--> 2 (grant, fair) --13--> 2 (grant, fair)
    let edges = [(0, 1, 10), (1, 0, 11), (0, 2, 12), (2, 2, 13)];
    let eval = |s: usize, a: &String| {
        matches!(
            (s, a.as_str()),
            (0, "req") | (1, "spin") | (2, "grant") | (2, "fair")
        )
    };
    let fmt = |a: &String| a.clone();

    let response = LtlFormula::Always {
        arg: Box::new(LtlFormula::Implies {
            lhs: Box::new(ltl_atom("req")),
            rhs: Box::new(LtlFormula::Eventually {
                arg: Box::new(ltl_atom("grant")),
            }),
        }),
    };

    // Without fairness, the 0 <-> 1 loop violates response.
    let unfair = check_ltl_graph(3, 0, &edges, &response, &[], eval, fmt);
    assert!(!unfair.satisfied);
    let lasso = unfair.trace.unwrap();
    assert_eq!(lasso.prefix_states.first(), Some(&0));
    assert!(!lasso.cycle_states.is_empty());
    assert_eq!(lasso.cycle_states.len(), lasso.cycle_edges.len());
    assert!(lasso.cycle_states.contains(&0));
    assert!(lasso.cycle_states.contains(&1));

    // With Justice(fair), the 0 <-> 1 loop is excluded, so response holds non-vacuously.
    let justice = [FairnessConstraint::Justice {
        atom: "fair".to_owned(),
    }];
    let fair = check_ltl_graph(3, 0, &edges, &response, &justice, eval, fmt);
    assert!(fair.satisfied);
    assert!(!fair.vacuous);
}

#[test]
fn ltl_compassion_streett_sub_scc_decomposition() {
    // Subtle Streett test:
    //   SCC {0, 1, 2}:
    //     0 (bad, enabled) --1--> 1 (bad)
    //     1 (bad) --2--> 2 (bad)
    //     2 (bad) --3--> 1 (bad)   <-- sub-cycle {1, 2} NEVER visits `enabled`!
    //     2 (bad) --4--> 0 (bad, enabled)
    //     0 (bad, enabled) --5--> 3 (good, taken) [sink]
    // Under Compassion(enabled -> taken):
    //   The whole SCC {0,1,2} has `enabled` at 0 and no `taken`,
    //   YET the sub-cycle 1 <-> 2 avoids `enabled` completely and still violates `F good`!
    //   A sound & complete Streett checker MUST find that fair counterexample!
    let edges = [(0, 1, 1), (1, 2, 2), (2, 1, 3), (2, 0, 4), (0, 3, 5)];
    let eval = |s: usize, a: &String| {
        matches!((s, a.as_str()), (0, "enabled") | (3, "good") | (3, "taken"))
    };
    let fmt = |a: &String| a.clone();

    let prop = LtlFormula::Eventually {
        arg: Box::new(ltl_atom("good")),
    };
    let compassion = [FairnessConstraint::Compassion {
        enabled: "enabled".to_owned(),
        taken: "taken".to_owned(),
    }];

    let res = check_ltl_graph(4, 0, &edges, &prop, &compassion, eval, fmt);
    assert!(
        !res.satisfied,
        "sub-cycle 1 <-> 2 avoids `enabled`, so it is fair and violates F good"
    );
    let lasso = res.trace.unwrap();
    assert!(!lasso.cycle_states.contains(&0));
    assert!(lasso.cycle_states.contains(&1));
    assert!(lasso.cycle_states.contains(&2));

    // If state 1 ALSO has `enabled`, then NO sub-cycle inside {0,1,2} avoids `enabled`,
    // so every fair path must reach 3 (good) and `F good` holds!
    let eval_all_en = |s: usize, a: &String| {
        matches!(
            (s, a.as_str()),
            (0 | 1, "enabled") | (3, "good") | (3, "taken")
        )
    };
    let res2 = check_ltl_graph(4, 0, &edges, &prop, &compassion, eval_all_en, fmt);
    assert!(res2.satisfied);
}

#[test]
fn ltl_non_vacuity_and_explanations() {
    let edges = [(0, 1, 1)];
    let eval = |s: usize, a: &String| s == 1 && a == "done";
    let fmt = |a: &String| a.clone();

    let vacuous_ltl = LtlFormula::Always {
        arg: Box::new(LtlFormula::Implies {
            lhs: Box::new(ltl_atom("impossible")),
            rhs: Box::new(LtlFormula::Eventually {
                arg: Box::new(ltl_atom("done")),
            }),
        }),
    };
    let res = check_ltl_graph(2, 0, &edges, &vacuous_ltl, &[], eval, fmt);
    assert!(res.satisfied);
    assert!(res.vacuous);
    assert_eq!(res.vacuous_antecedents, vec!["impossible".to_owned()]);

    let ctl_text = explain_ctl(
        &CtlFormula::Ag {
            arg: Box::new(CtlFormula::Implies {
                lhs: Box::new(ctl_atom("locked")),
                rhs: Box::new(CtlFormula::Af {
                    arg: Box::new(ctl_atom("unlocked")),
                }),
            }),
        },
        fmt,
    );
    assert!(ctl_text.contains("locked"));
    assert!(ctl_text.contains("unlocked"));

    let ltl_text = explain_ltl(
        &vacuous_ltl,
        &[FairnessConstraint::Justice {
            atom: "worker".to_owned(),
        }],
        fmt,
    );
    assert!(ltl_text.contains("impossible"));
    assert!(ltl_text.contains("done"));
    assert!(ltl_text.contains("worker"));
}

// ──────────────────── ReachabilityGraph Convenience Wrappers ────────────────────

#[test]
fn check_ctl_and_ltl_wrappers_on_petri_net() {
    let mut b = UniversalBuilder::new();
    let start = b.add_marked_place(
        "start",
        UniversalPlace::labeled("start").with_role(PlaceRoleTag::Control(ControlSub::FunctionStart)),
        1,
    );
    let mid = b.add_marked_place(
        "mid",
        UniversalPlace::labeled("mid").with_role(PlaceRoleTag::Control(ControlSub::BasicBlock)),
        0,
    );
    let end = b.add_marked_place(
        "end",
        UniversalPlace::labeled("end").with_role(PlaceRoleTag::Control(ControlSub::FunctionEnd)),
        0,
    );
    let lock = b.add_marked_place(
        "mtx",
        UniversalPlace::labeled("mtx").with_role(PlaceRoleTag::Resource),
        1,
    );

    let t_acq = b.add_labeled_transition("acquire", "lock(0)");
    b.add_input(start, t_acq, 1);
    b.add_input(lock, t_acq, 1);
    b.add_output(t_acq, mid, 1);

    let t_rel = b.add_labeled_transition("release", "unlock(0)");
    b.add_input(mid, t_rel, 1);
    b.add_output(t_rel, end, 1);
    b.add_output(t_rel, lock, 1);

    let model = b.build_model();
    let graph = explore(
        &model.net,
        model.initial_count_marking().unwrap(),
        &AnalysisConfig::default(),
    );

    let eval_state = |m: &unipn::Marking, a: &String| match a.as_str() {
        "held" => m.tokens(lock) == 0,
        "free" => m.tokens(lock) == 1,
        "finished" => m.tokens(end) == 1,
        _ => false,
    };
    let fmt = |a: &String| a.clone();

    // CTL: AG(held -> AF free) & AF finished
    let ctl_prop = CtlFormula::And {
        args: vec![
            CtlFormula::Ag {
                arg: Box::new(CtlFormula::Implies {
                    lhs: Box::new(ctl_atom("held")),
                    rhs: Box::new(CtlFormula::Af {
                        arg: Box::new(ctl_atom("free")),
                    }),
                }),
            },
            CtlFormula::Af {
                arg: Box::new(ctl_atom("finished")),
            },
        ],
    };
    let ctl_res = check_ctl(&graph, &ctl_prop, eval_state, fmt);
    assert!(ctl_res.satisfied);
    assert!(!ctl_res.vacuous);

    // LTL: G(held -> F free) & F(finished & free)
    let ltl_prop = LtlFormula::And {
        args: vec![
            LtlFormula::Always {
                arg: Box::new(LtlFormula::Implies {
                    lhs: Box::new(ltl_atom("held")),
                    rhs: Box::new(LtlFormula::Eventually {
                        arg: Box::new(ltl_atom("free")),
                    }),
                }),
            },
            LtlFormula::Eventually {
                arg: Box::new(LtlFormula::And {
                    args: vec![ltl_atom("finished"), ltl_atom("free")],
                }),
            },
        ],
    };
    let ltl_res = check_ltl(&graph, &ltl_prop, &[], eval_state, fmt);
    assert!(ltl_res.satisfied);
    assert!(!ltl_res.vacuous);
}

#[test]
fn scoped_vacuity_checks_initial_next_and_future_positions() {
    // 2-state graph: 0 (r) -> 1 (p) [sink]. `q` holds nowhere.
    let edges = [(0, 1, 1)];
    let eval = |s: usize, a: &String| (s == 0 && a == "r") || (s == 1 && a == "p");
    let fmt = |a: &String| a.clone();

    // Top-level implication: p only holds at 1, not at initial state 0.
    let ctl_top = CtlFormula::Implies {
        lhs: Box::new(ctl_atom("p")),
        rhs: Box::new(ctl_atom("q")),
    };
    let ltl_top = LtlFormula::Implies {
        lhs: Box::new(ltl_atom("p")),
        rhs: Box::new(ltl_atom("q")),
    };
    let r_ctl_top = check_ctl_graph(2, 0, &edges, &ctl_top, eval, fmt);
    assert!(r_ctl_top.satisfied && r_ctl_top.vacuous);
    assert_eq!(r_ctl_top.vacuous_antecedents, vec!["p".to_owned()]);
    let r_ltl_top = check_ltl_graph(2, 0, &edges, &ltl_top, &[], eval, fmt);
    assert!(r_ltl_top.satisfied && r_ltl_top.vacuous);
    assert_eq!(r_ltl_top.vacuous_antecedents, vec!["p".to_owned()]);

    // AX / X implication: r only holds at 0, never at step 1 (state 1).
    let ctl_next = CtlFormula::Ax {
        arg: Box::new(CtlFormula::Implies {
            lhs: Box::new(ctl_atom("r")),
            rhs: Box::new(ctl_atom("q")),
        }),
    };
    let ltl_next = LtlFormula::Next {
        arg: Box::new(LtlFormula::Implies {
            lhs: Box::new(ltl_atom("r")),
            rhs: Box::new(ltl_atom("q")),
        }),
    };
    let r_ctl_next = check_ctl_graph(2, 0, &edges, &ctl_next, eval, fmt);
    assert!(r_ctl_next.satisfied && r_ctl_next.vacuous);
    assert_eq!(r_ctl_next.vacuous_antecedents, vec!["r".to_owned()]);
    let r_ltl_next = check_ltl_graph(2, 0, &edges, &ltl_next, &[], eval, fmt);
    assert!(r_ltl_next.satisfied && r_ltl_next.vacuous);
    assert_eq!(r_ltl_next.vacuous_antecedents, vec!["r".to_owned()]);

    // AG AX / G X implication: r never holds at any step depth >= 1.
    let ctl_ag_ax = CtlFormula::Ag {
        arg: Box::new(ctl_next),
    };
    let ltl_g_x = LtlFormula::Always {
        arg: Box::new(ltl_next),
    };
    let r_ctl_ag_ax = check_ctl_graph(2, 0, &edges, &ctl_ag_ax, eval, fmt);
    assert!(r_ctl_ag_ax.satisfied && r_ctl_ag_ax.vacuous);
    assert_eq!(r_ctl_ag_ax.vacuous_antecedents, vec!["r".to_owned()]);
    let r_ltl_g_x = check_ltl_graph(2, 0, &edges, &ltl_g_x, &[], eval, fmt);
    assert!(r_ltl_g_x.satisfied && r_ltl_g_x.vacuous);
    assert_eq!(r_ltl_g_x.vacuous_antecedents, vec!["r".to_owned()]);

    // Non-vacuous AX / X implication: p holds at step 1 (state 1).
    let ctl_non_vac = CtlFormula::Ax {
        arg: Box::new(CtlFormula::Implies {
            lhs: Box::new(ctl_atom("p")),
            rhs: Box::new(CtlFormula::True),
        }),
    };
    let ltl_non_vac = LtlFormula::Next {
        arg: Box::new(LtlFormula::Implies {
            lhs: Box::new(ltl_atom("p")),
            rhs: Box::new(LtlFormula::True),
        }),
    };
    let r_ctl_nv = check_ctl_graph(2, 0, &edges, &ctl_non_vac, eval, fmt);
    assert!(r_ctl_nv.satisfied && !r_ctl_nv.vacuous);
    let r_ltl_nv = check_ltl_graph(2, 0, &edges, &ltl_non_vac, &[], eval, fmt);
    assert!(r_ltl_nv.satisfied && !r_ltl_nv.vacuous);
}
