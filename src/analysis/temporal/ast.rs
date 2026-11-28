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

/// Fairness assumptions restricting infinite paths evaluated by LTL checking.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FairnessConstraint<A> {
    /// Weak fairness (Büchi): `GF atom`.
    Justice { atom: A },
    /// Strong fairness (Streett): `GF enabled -> GF taken`.
    Compassion { enabled: A, taken: A },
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

