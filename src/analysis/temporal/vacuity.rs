use super::ast::{CtlFormula, LtlFormula};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AntecedentScope {
    /// Implication evaluated at exact step depth `k` from the initial state (`k = 0` is initial, `k = 1` is `X`/`AX`).
    ExactStep(usize),
    /// Implication evaluated at any step depth `>= k` from the initial state (`k = 0` is globally reachable).
    FromStep(usize),
}

impl AntecedentScope {
    fn next(self) -> Self {
        match self {
            Self::ExactStep(k) => Self::ExactStep(k.saturating_add(1)),
            Self::FromStep(k) => Self::FromStep(k.saturating_add(1)),
        }
    }

    fn future(self) -> Self {
        match self {
            Self::ExactStep(k) | Self::FromStep(k) => Self::FromStep(k),
        }
    }
}

pub(super) fn collect_ctl_antecedents<'a, A>(
    formula: &'a CtlFormula<A>,
    out: &mut Vec<(&'a CtlFormula<A>, AntecedentScope)>,
) {
    collect_ctl_antecedents_scoped(formula, AntecedentScope::ExactStep(0), out);
}

fn collect_ctl_antecedents_scoped<'a, A>(
    formula: &'a CtlFormula<A>,
    scope: AntecedentScope,
    out: &mut Vec<(&'a CtlFormula<A>, AntecedentScope)>,
) {
    match formula {
        CtlFormula::Implies { lhs, rhs } => {
            out.push((lhs, scope));
            collect_ctl_antecedents_scoped(rhs, scope, out);
        }
        CtlFormula::And { args } => {
            for arg in args {
                collect_ctl_antecedents_scoped(arg, scope, out);
            }
        }
        CtlFormula::Ax { arg } => {
            collect_ctl_antecedents_scoped(arg, scope.next(), out);
        }
        CtlFormula::Ag { arg } | CtlFormula::Af { arg } => {
            collect_ctl_antecedents_scoped(arg, scope.future(), out);
        }
        CtlFormula::Au { rhs, .. } => {
            collect_ctl_antecedents_scoped(rhs, scope.future(), out);
        }
        _ => {}
    }
}

pub(super) fn collect_ltl_antecedents<'a, A>(
    formula: &'a LtlFormula<A>,
    out: &mut Vec<(&'a LtlFormula<A>, AntecedentScope)>,
) {
    collect_ltl_antecedents_scoped(formula, AntecedentScope::ExactStep(0), out);
}

fn collect_ltl_antecedents_scoped<'a, A>(
    formula: &'a LtlFormula<A>,
    scope: AntecedentScope,
    out: &mut Vec<(&'a LtlFormula<A>, AntecedentScope)>,
) {
    match formula {
        LtlFormula::Implies { lhs, rhs } => {
            out.push((lhs, scope));
            collect_ltl_antecedents_scoped(rhs, scope, out);
        }
        LtlFormula::And { args } => {
            for arg in args {
                collect_ltl_antecedents_scoped(arg, scope, out);
            }
        }
        LtlFormula::Next { arg } => {
            collect_ltl_antecedents_scoped(arg, scope.next(), out);
        }
        LtlFormula::Always { arg } => {
            collect_ltl_antecedents_scoped(arg, scope.future(), out);
        }
        _ => {}
    }
}
