use super::ast::{CtlFormula, FairnessConstraint, LtlFormula};

// ──────────────────── Human-Readable Renderers ────────────────────

/// Render a CTL formula as a deterministic, human-readable explanation.
pub fn explain_ctl<A>(formula: &CtlFormula<A>, fmt_atom: impl Fn(&A) -> String) -> String {
    explain_ctl_inner(formula, &fmt_atom, false)
}

pub(super) fn explain_ctl_inner<A>(
    formula: &CtlFormula<A>,
    fmt_atom: &impl Fn(&A) -> String,
    parenthesize: bool,
) -> String {
    let wrap = |s: String| {
        if parenthesize { format!("({s})") } else { s }
    };
    match formula {
        CtlFormula::True => "true".to_owned(),
        CtlFormula::False => "false".to_owned(),
        CtlFormula::Atom { atom } => fmt_atom(atom),
        CtlFormula::Not { arg } => {
            let inner = explain_ctl_inner(
                arg,
                fmt_atom,
                !matches!(
                    **arg,
                    CtlFormula::Atom { .. } | CtlFormula::True | CtlFormula::False
                ),
            );
            format!("not {inner}")
        }
        CtlFormula::And { args } => match args.as_slice() {
            [] => "true".to_owned(),
            [only] => explain_ctl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ctl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" and "))
            }
        },
        CtlFormula::Or { args } => match args.as_slice() {
            [] => "false".to_owned(),
            [only] => explain_ctl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ctl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" or "))
            }
        },
        CtlFormula::Implies { lhs, rhs } => {
            let l = explain_ctl_inner(lhs, fmt_atom, true);
            let r = explain_ctl_inner(rhs, fmt_atom, true);
            wrap(format!("if {l} then {r}"))
        }
        CtlFormula::Ex { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("there exists a next step where {inner}"))
        }
        CtlFormula::Ax { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("at every next step, {inner}"))
        }
        CtlFormula::Ef { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("there exists a path reaching {inner}"))
        }
        CtlFormula::Af { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("eventually on every path, {inner}"))
        }
        CtlFormula::Eg { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("there exists a path where always {inner}"))
        }
        CtlFormula::Ag { arg } => {
            let inner = explain_ctl_inner(arg, fmt_atom, false);
            wrap(format!("always on every path, {inner}"))
        }
        CtlFormula::Eu { lhs, rhs } => {
            let l = explain_ctl_inner(lhs, fmt_atom, true);
            let r = explain_ctl_inner(rhs, fmt_atom, true);
            wrap(format!("there exists a path where {l} holds until {r}"))
        }
        CtlFormula::Au { lhs, rhs } => {
            let l = explain_ctl_inner(lhs, fmt_atom, true);
            let r = explain_ctl_inner(rhs, fmt_atom, true);
            wrap(format!("on every path, {l} holds until {r}"))
        }
    }
}

/// Render an LTL formula and its fairness constraints as a deterministic,
/// human-readable explanation.
pub fn explain_ltl<A>(
    formula: &LtlFormula<A>,
    fairness: &[FairnessConstraint<A>],
    fmt_atom: impl Fn(&A) -> String,
) -> String {
    let body = explain_ltl_inner(formula, &fmt_atom, false);
    if fairness.is_empty() {
        return body;
    }
    let fair_parts: Vec<String> = fairness
        .iter()
        .map(|f| match f {
            FairnessConstraint::Justice { atom } => {
                format!("infinitely often {}", fmt_atom(atom))
            }
            FairnessConstraint::Compassion { enabled, taken } => format!(
                "if infinitely often {} then infinitely often {}",
                fmt_atom(enabled),
                fmt_atom(taken)
            ),
            FairnessConstraint::JusticeExpr { expr } => {
                format!("infinitely often {}", expr.format(&fmt_atom))
            }
            FairnessConstraint::CompassionExpr { enabled, taken } => format!(
                "if infinitely often {} then infinitely often {}",
                enabled.format(&fmt_atom),
                taken.format(&fmt_atom)
            ),
        })
        .collect();
    format!("{body} (under fairness: {})", fair_parts.join("; "))
}

pub fn explain_ltl_inner<A>(
    formula: &LtlFormula<A>,
    fmt_atom: &impl Fn(&A) -> String,
    parenthesize: bool,
) -> String {
    let wrap = |s: String| {
        if parenthesize { format!("({s})") } else { s }
    };
    match formula {
        LtlFormula::True => "true".to_owned(),
        LtlFormula::False => "false".to_owned(),
        LtlFormula::Atom { atom } => fmt_atom(atom),
        LtlFormula::Not { arg } => {
            let inner = explain_ltl_inner(
                arg,
                fmt_atom,
                !matches!(
                    **arg,
                    LtlFormula::Atom { .. } | LtlFormula::True | LtlFormula::False
                ),
            );
            format!("not {inner}")
        }
        LtlFormula::And { args } => match args.as_slice() {
            [] => "true".to_owned(),
            [only] => explain_ltl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ltl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" and "))
            }
        },
        LtlFormula::Or { args } => match args.as_slice() {
            [] => "false".to_owned(),
            [only] => explain_ltl_inner(only, fmt_atom, parenthesize),
            many => {
                let parts: Vec<String> = many
                    .iter()
                    .map(|a| explain_ltl_inner(a, fmt_atom, true))
                    .collect();
                wrap(parts.join(" or "))
            }
        },
        LtlFormula::Implies { lhs, rhs } => {
            let l = explain_ltl_inner(lhs, fmt_atom, true);
            let r = explain_ltl_inner(rhs, fmt_atom, true);
            wrap(format!("if {l} then {r}"))
        }
        LtlFormula::Next { arg } => {
            let inner = explain_ltl_inner(arg, fmt_atom, false);
            wrap(format!("at the next step, {inner}"))
        }
        LtlFormula::Eventually { arg } => {
            let inner = explain_ltl_inner(arg, fmt_atom, false);
            wrap(format!("eventually {inner}"))
        }
        LtlFormula::Always { arg } => {
            let inner = explain_ltl_inner(arg, fmt_atom, false);
            wrap(format!("always {inner}"))
        }
        LtlFormula::Until { lhs, rhs } => {
            let l = explain_ltl_inner(lhs, fmt_atom, true);
            let r = explain_ltl_inner(rhs, fmt_atom, true);
            wrap(format!("{l} holds until {r}"))
        }
        LtlFormula::Release { lhs, rhs } => {
            let l = explain_ltl_inner(lhs, fmt_atom, true);
            let r = explain_ltl_inner(rhs, fmt_atom, true);
            wrap(format!("{r} holds until and including {l} (or forever)"))
        }
    }
}
