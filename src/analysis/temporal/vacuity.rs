use super::ast::{CtlFormula, LtlFormula};

pub(super) fn collect_ctl_antecedents<'a, A>(formula: &'a CtlFormula<A>, out: &mut Vec<&'a CtlFormula<A>>) {
    match formula {
        CtlFormula::Implies { lhs, rhs } => {
            out.push(lhs);
            collect_ctl_antecedents(rhs, out);
        }
        CtlFormula::And { args } => {
            for arg in args {
                collect_ctl_antecedents(arg, out);
            }
        }
        CtlFormula::Ag { arg } | CtlFormula::Af { arg } | CtlFormula::Ax { arg } => {
            collect_ctl_antecedents(arg, out);
        }
        CtlFormula::Au { rhs, .. } => {
            collect_ctl_antecedents(rhs, out);
        }
        _ => {}
    }
}

pub(super) fn collect_ltl_antecedents<'a, A>(formula: &'a LtlFormula<A>, out: &mut Vec<&'a LtlFormula<A>>) {
    match formula {
        LtlFormula::Implies { lhs, rhs } => {
            out.push(lhs);
            collect_ltl_antecedents(rhs, out);
        }
        LtlFormula::And { args } => {
            for arg in args {
                collect_ltl_antecedents(arg, out);
            }
        }
        LtlFormula::Always { arg } | LtlFormula::Next { arg } => {
            collect_ltl_antecedents(arg, out);
        }
        _ => {}
    }
}
