use serde::{Deserialize, Serialize};

// ──────────────────── Formulas & Fairness ────────────────────

/// A Computation Tree Logic (CTL) state formula parameterized by atomic
/// proposition type `A`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CtlFormula<A> {
    True,
    False,
    Atom {
        atom: A,
    },
    Not {
        arg: Box<CtlFormula<A>>,
    },
    And {
        args: Vec<CtlFormula<A>>,
    },
    Or {
        args: Vec<CtlFormula<A>>,
    },
    Implies {
        lhs: Box<CtlFormula<A>>,
        rhs: Box<CtlFormula<A>>,
    },
    Ex {
        arg: Box<CtlFormula<A>>,
    },
    Ax {
        arg: Box<CtlFormula<A>>,
    },
    Ef {
        arg: Box<CtlFormula<A>>,
    },
    Af {
        arg: Box<CtlFormula<A>>,
    },
    Eg {
        arg: Box<CtlFormula<A>>,
    },
    Ag {
        arg: Box<CtlFormula<A>>,
    },
    Eu {
        lhs: Box<CtlFormula<A>>,
        rhs: Box<CtlFormula<A>>,
    },
    Au {
        lhs: Box<CtlFormula<A>>,
        rhs: Box<CtlFormula<A>>,
    },
}

/// A Linear Temporal Logic (LTL) path formula parameterized by atomic
/// proposition type `A`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum LtlFormula<A> {
    True,
    False,
    Atom {
        atom: A,
    },
    Not {
        arg: Box<LtlFormula<A>>,
    },
    And {
        args: Vec<LtlFormula<A>>,
    },
    Or {
        args: Vec<LtlFormula<A>>,
    },
    Implies {
        lhs: Box<LtlFormula<A>>,
        rhs: Box<LtlFormula<A>>,
    },
    Next {
        arg: Box<LtlFormula<A>>,
    },
    Eventually {
        arg: Box<LtlFormula<A>>,
    },
    Always {
        arg: Box<LtlFormula<A>>,
    },
    Until {
        lhs: Box<LtlFormula<A>>,
        rhs: Box<LtlFormula<A>>,
    },
    Release {
        lhs: Box<LtlFormula<A>>,
        rhs: Box<LtlFormula<A>>,
    },
}

/// Propositional Boolean expression over atoms used inside compound fairness
/// constraints.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FairnessExpr<A> {
    True,
    False,
    Atom {
        atom: A,
    },
    Not {
        arg: Box<FairnessExpr<A>>,
    },
    And {
        args: Vec<FairnessExpr<A>>,
    },
    Or {
        args: Vec<FairnessExpr<A>>,
    },
}

impl<A> FairnessExpr<A> {
    /// Evaluate this Boolean fairness expression against a point-wise atom predicate.
    pub fn eval(&self, eval_atom: &impl Fn(&A) -> bool) -> bool {
        match self {
            Self::True => true,
            Self::False => false,
            Self::Atom { atom } => eval_atom(atom),
            Self::Not { arg } => !arg.eval(eval_atom),
            Self::And { args } => args.iter().all(|a| a.eval(eval_atom)),
            Self::Or { args } => args.iter().any(|a| a.eval(eval_atom)),
        }
    }

    /// Render a deterministic human-readable description.
    pub fn format(&self, fmt_atom: &impl Fn(&A) -> String) -> String {
        match self {
            Self::True => "true".to_owned(),
            Self::False => "false".to_owned(),
            Self::Atom { atom } => fmt_atom(atom),
            Self::Not { arg } => format!("not ({})", arg.format(fmt_atom)),
            Self::And { args } => {
                let parts: Vec<String> = args.iter().map(|a| a.format(fmt_atom)).collect();
                format!("({})", parts.join(" and "))
            }
            Self::Or { args } => {
                let parts: Vec<String> = args.iter().map(|a| a.format(fmt_atom)).collect();
                format!("({})", parts.join(" or "))
            }
        }
    }
}

/// Fairness assumptions restricting infinite paths evaluated by CTL/LTL checking.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FairnessConstraint<A> {
    /// Weak fairness (Büchi): `GF atom`.
    Justice { atom: A },
    /// Strong fairness (Streett): `GF enabled -> GF taken`.
    Compassion { enabled: A, taken: A },
    /// Compound weak fairness: `GF expr`.
    JusticeExpr { expr: FairnessExpr<A> },
    /// Compound strong fairness: `GF enabled -> GF taken`.
    CompassionExpr {
        enabled: FairnessExpr<A>,
        taken: FairnessExpr<A>,
    },
}

/// Past-time Linear Temporal Logic (ptLTL) formula parameterized by atomic
/// proposition type `A`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PastLtlFormula<A> {
    True,
    False,
    Atom {
        atom: A,
    },
    Not {
        arg: Box<PastLtlFormula<A>>,
    },
    And {
        args: Vec<PastLtlFormula<A>>,
    },
    Or {
        args: Vec<PastLtlFormula<A>>,
    },
    Implies {
        lhs: Box<PastLtlFormula<A>>,
        rhs: Box<PastLtlFormula<A>>,
    },
    Yesterday {
        arg: Box<PastLtlFormula<A>>,
    },
    Once {
        arg: Box<PastLtlFormula<A>>,
    },
    Historically {
        arg: Box<PastLtlFormula<A>>,
    },
    Since {
        lhs: Box<PastLtlFormula<A>>,
        rhs: Box<PastLtlFormula<A>>,
    },
}

// ──────────────────── Results & Traces ────────────────────

/// A finite path or infinite lasso path in a transition graph.
///
/// - `prefix_states` has length `k + 1` and `prefix_edges` has length `k`
///   (connecting `prefix_states[i] -> prefix_states[i + 1]`).
/// - For a finite counterexample/witness (e.g. violating `AG p` or witnessing
///   `EF p`), `cycle_states` and `cycle_edges` are empty.
/// - For a real cyclic lasso `c_0 -> c_1 -> ... -> c_{m-1} -> c_0`,
///   `cycle_states` has length `m` and `cycle_edges` has length `m`, with
///   `prefix_states.last() == cycle_states.first()`.
/// - For a sink state stuttering forever via its implicit self-loop,
///   `cycle_states == [sink]` and `cycle_edges` is empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LassoTrace {
    pub prefix_states: Vec<usize>,
    pub prefix_edges: Vec<usize>,
    pub cycle_states: Vec<usize>,
    pub cycle_edges: Vec<usize>,
}

/// Outcome of CTL or LTL model checking.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemporalCheckResult {
    pub satisfied: bool,
    pub vacuous: bool,
    pub vacuous_antecedents: Vec<String>,
    pub trace: Option<LassoTrace>,
}

