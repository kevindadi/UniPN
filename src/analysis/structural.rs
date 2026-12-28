//! Zero-dependency linear solver interface, P/T state-equation reachability
//! pruning, and profile-aware structural proof traits.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::net::{ArcDir, CapacityPolicy, Marking, Net, NetSchema, NodeLabel, PlaceCapacity, PlaceId};
use crate::universal::{ProfileFlag, UnipnProfile, UniversalModel};

use super::invariants::{FarkasLimits, InvariantStatus, p_invariant_status, p_semiflows};

/// Comparison operator for a linear constraint row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LinearSense {
    Le,
    Eq,
    Ge,
}

/// Objective direction for a [`LinearProgram`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LinearOptDir {
    Minimize,
    Maximize,
}

/// Variable bounds and objective coefficient inside a [`LinearProgram`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinearVarSpec {
    pub lower: f64,
    pub upper: Option<f64>,
    pub obj: f64,
}

/// Sparse linear constraint `sum coeff_i * x_{var_i} (<= | = | >=) rhs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinearConstraint {
    pub terms: Vec<(usize, f64)>,
    pub sense: LinearSense,
    pub rhs: f64,
}

/// Solver-independent linear program formulation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinearProgram {
    pub direction: LinearOptDir,
    pub vars: Vec<LinearVarSpec>,
    pub constraints: Vec<LinearConstraint>,
}

/// Outcome returned by a [`LinearSolver`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LinearSolution {
    Optimal { objective: f64, values: Vec<f64> },
    Infeasible,
    Unbounded,
    Error(String),
}

/// Injectable LP solver trait keeping UniPN free of external solver crates.
pub trait LinearSolver {
    /// Solve `lp` and report feasibility / optimality.
    fn solve(&self, lp: &LinearProgram) -> LinearSolution;
}

/// Result of checking `M_0 + C*x - drain >= target_ge` via [`LinearSolver`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StateEquationVerdict {
    /// LP relaxation proved no firing sequence can reach `target_ge`.
    ProvenUnreachable,
    /// State-equation relaxation is feasible (does not guarantee concrete reachability).
    LinearlyFeasible,
    /// Model profile or arc semantics cannot be soundly bounded by the linear relaxation.
    SkippedUnsupportedProfile { reason: String },
    /// Underlying [`LinearSolver`] reported an error.
    SolverError(String),
}

/// Sound relaxed P/T state-equation reachability check over any [`Net<S>`]
/// whose place capacity implements [`PlaceCapacity`].
///
/// - Omits rows for places mutated by `Reset` or non-trivial `Broadcast` arcs.
/// - Adds non-negative `drain_p >= 0` slack variables for finite-capacity places
///   using [`CapacityPolicy::Clamp`].
pub fn check_net_state_equation_reachability<S, Sol>(
    net: &Net<S>,
    initial: &Marking<usize>,
    target_ge: &[(PlaceId, usize)],
    solver: &Sol,
) -> StateEquationVerdict
where
    S: NetSchema,
    S::Capacity: PlaceCapacity,
    Sol: LinearSolver,
{
    let mut non_conservative: BTreeSet<PlaceId> = BTreeSet::new();
    for arc in net.arcs() {
        match arc.direction {
            ArcDir::Reset => {
                non_conservative.insert(arc.place);
            }
            ArcDir::Broadcast { to } => {
                non_conservative.insert(arc.place);
                non_conservative.insert(to);
            }
            ArcDir::Input | ArcDir::Output | ArcDir::Read | ArcDir::Inhibitor => {}
        }
    }

    let num_trans = net.num_transitions();
    let mut vars: Vec<LinearVarSpec> = (0..num_trans)
        .map(|_| LinearVarSpec {
            lower: 0.0,
            upper: None,
            obj: 0.0,
        })
        .collect();

    let incidence = net.incidence();
    let mut constraints = Vec::new();
    for p in &net.places {
        if non_conservative.contains(&p.id) {
            continue;
        }
        let mut terms: Vec<(usize, f64)> = Vec::new();
        for t in net.transition_ids() {
            let delta =
                incidence.post_weight(p.id, t) as f64 - incidence.pre_weight(p.id, t) as f64;
            if delta != 0.0 {
                terms.push((t.index(), delta));
            }
        }
        if p.capacity.capacity_policy() == CapacityPolicy::Clamp && p.capacity.capacity().is_some()
        {
            let drain_var = vars.len();
            vars.push(LinearVarSpec {
                lower: 0.0,
                upper: None,
                obj: 0.0,
            });
            terms.push((drain_var, -1.0));
        }
        let target = target_ge
            .iter()
            .filter(|&&(tp, _)| tp == p.id)
            .map(|&(_, v)| v)
            .max()
            .unwrap_or(0);
        let init_val = initial.tokens(p.id) as f64;
        let rhs = target as f64 - init_val;
        constraints.push(LinearConstraint {
            terms,
            sense: LinearSense::Ge,
            rhs,
        });
    }

    let lp = LinearProgram {
        direction: LinearOptDir::Minimize,
        vars,
        constraints,
    };
    match solver.solve(&lp) {
        LinearSolution::Infeasible => StateEquationVerdict::ProvenUnreachable,
        LinearSolution::Optimal { .. } | LinearSolution::Unbounded => {
            StateEquationVerdict::LinearlyFeasible
        }
        LinearSolution::Error(err) => StateEquationVerdict::SolverError(err),
    }
}

/// Sound relaxed P/T state-equation reachability check over any
/// [`UniversalModel`] using an injected [`LinearSolver`].
pub fn check_state_equation_reachability<PL, TL, PE, TE, AE, Sol: LinearSolver>(
    model: &UniversalModel<PL, TL, PE, TE, AE>,
    target_ge: &[(PlaceId, usize)],
    solver: &Sol,
) -> StateEquationVerdict {
    if model.profiles.has_parametric() {
        return StateEquationVerdict::SkippedUnsupportedProfile {
            reason: "parametric models require parameter instantiation before linear checking"
                .to_string(),
        };
    }
    let Some(m0) = model.initial_count_marking() else {
        return StateEquationVerdict::SkippedUnsupportedProfile {
            reason: "symbolic initial marking is not supported by linear state equation"
                .to_string(),
        };
    };

    for arc in model.net.arcs() {
        if matches!(arc.direction, ArcDir::Input | ArcDir::Output)
            && let Some(data) = &arc.inscription
            && (!data.input_patterns.is_empty()
                || !data.output_terms.is_empty()
                || data.arc_expr.is_some())
        {
            return StateEquationVerdict::SkippedUnsupportedProfile {
                reason: "colored/dynamic arc expressions are outside the linear state equation"
                    .to_string(),
            };
        }
    }

    check_net_state_equation_reachability(&model.net, &m0, target_ge, solver)
}

/// Structural verification queries answered by a [`StructuralProver`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StructuralProperty {
    DeadlockFreedom,
    MutualExclusion { p1: PlaceId, p2: PlaceId },
    PlaceUnreachable { place: PlaceId },
}

/// Outcome returned by a [`StructuralProver`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StructuralVerdict {
    Proven {
        detail: String,
    },
    RefutedOrPotential {
        witness_places: Vec<PlaceId>,
        detail: String,
    },
    Inconclusive {
        reason: String,
    },
}

/// Profile-aware structural proof trait covering invariants, Siphon/Trap
/// deadlock checks, and custom domain provers.
pub trait StructuralProver<PL = String, TL = String, PE = (), TE = (), AE = ()> {
    /// Human-readable prover identifier.
    fn name(&self) -> &'static str;

    /// Profile flags under which this prover can produce sound proofs.
    fn supported_profiles(&self) -> UnipnProfile;

    /// Attempt to prove or refute `prop` structurally on `model`.
    fn prove(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        prop: &StructuralProperty,
    ) -> StructuralVerdict;
}

/// Built-in [`StructuralProver`] deriving mutual-exclusion and unreachability
/// proofs from Farkas P-semiflows verified via [`UniversalModel::p_invariant_status`].
#[derive(Clone, Copy, Debug, Default)]
pub struct PInvariantProver {
    pub limits: FarkasLimits,
}

impl PInvariantProver {
    /// Construct a P-invariant prover with the given Farkas row limit.
    pub fn new(limits: FarkasLimits) -> Self {
        Self { limits }
    }
}

impl<PL: NodeLabel, TL: NodeLabel, PE, TE, AE> StructuralProver<PL, TL, PE, TE, AE>
    for PInvariantProver
{
    fn name(&self) -> &'static str {
        "p-invariant"
    }

    fn supported_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN
            | ProfileFlag::ExtendedArcs
            | ProfileFlag::Priority
            | ProfileFlag::Data
            | ProfileFlag::Time
            | ProfileFlag::Color
    }

    fn prove(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        prop: &StructuralProperty,
    ) -> StructuralVerdict {
        if model.profiles.has_parametric() {
            return StructuralVerdict::Inconclusive {
                reason: "parametric initial markings require instantiation before P-invariant proof"
                    .to_string(),
            };
        }
        let flows = match p_semiflows(&model.net, self.limits) {
            Ok(f) => f,
            Err(err) => {
                return StructuralVerdict::Inconclusive {
                    reason: err.to_string(),
                };
            }
        };

        match prop {
            StructuralProperty::MutualExclusion { p1, p2 } => {
                if p1 == p2 {
                    return StructuralVerdict::Inconclusive {
                        reason: "mutual exclusion requires two distinct places".to_string(),
                    };
                }
                for flow in &flows {
                    if model.p_invariant_status(flow) != InvariantStatus::Holds {
                        continue;
                    }
                    let Some(total) = flow.weighted_sum(&model.initial) else {
                        continue;
                    };
                    let y1 = u128::from(flow.coefficient(*p1));
                    let y2 = u128::from(flow.coefficient(*p2));
                    if y1 > 0 && y2 > 0 && y1.saturating_add(y2) > total {
                        return StructuralVerdict::Proven {
                            detail: format!(
                                "P-invariant proves y[p{}] ({y1}) + y[p{}] ({y2}) > y^T M0 ({total})",
                                p1.index(),
                                p2.index()
                            ),
                        };
                    }
                }
                StructuralVerdict::Inconclusive {
                    reason: "no holding P-invariant excludes simultaneous marking".to_string(),
                }
            }
            StructuralProperty::PlaceUnreachable { place } => {
                for flow in &flows {
                    if model.p_invariant_status(flow) != InvariantStatus::Holds {
                        continue;
                    }
                    let Some(total) = flow.weighted_sum(&model.initial) else {
                        continue;
                    };
                    let yp = u128::from(flow.coefficient(*place));
                    if yp > total {
                        return StructuralVerdict::Proven {
                            detail: format!(
                                "P-invariant proves y[p{}] ({yp}) > y^T M0 ({total})",
                                place.index()
                            ),
                        };
                    }
                }
                StructuralVerdict::Inconclusive {
                    reason: "no holding P-invariant proves place unreachable".to_string(),
                }
            }
            StructuralProperty::DeadlockFreedom => StructuralVerdict::Inconclusive {
                reason: "P-invariants alone do not prove deadlock freedom; use a Siphon/Trap prover"
                    .to_string(),
            },
        }
    }
}

/// Schema-generic structural proof trait operating directly on any [`Net<S>`]
/// and its initial marking without requiring conversion to [`UniversalModel`].
pub trait NetStructuralProver<S: NetSchema> {
    /// Human-readable prover identifier.
    fn name(&self) -> &'static str;

    /// Attempt to prove or refute `prop` structurally on `(net, initial)`.
    fn prove_net(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        prop: &StructuralProperty,
    ) -> StructuralVerdict;
}

/// Built-in schema-generic [`NetStructuralProver`] deriving mutual-exclusion
/// and unreachability proofs from Farkas P-semiflows over any [`Net<S>`]
/// whose place capacities implement [`PlaceCapacity`].
///
/// Requires `Update = ()` and `ArcInscription = ()` so token conservation is
/// fully determined by structural arc weights. For [`UniversalModel`] nets
/// that may carry colored/dynamic arc terms, use [`PInvariantProver`]; for
/// custom schemas with extra-state-only updaters, call
/// [`p_semiflows`] and [`p_invariant_status`] directly.
#[derive(Clone, Copy, Debug, Default)]
pub struct NetPInvariantProver {
    pub limits: FarkasLimits,
}

impl NetPInvariantProver {
    /// Construct a schema-generic P-invariant prover with the given Farkas row limit.
    pub fn new(limits: FarkasLimits) -> Self {
        Self { limits }
    }
}

impl<S> NetStructuralProver<S> for NetPInvariantProver
where
    S: NetSchema<Update = (), ArcInscription = ()>,
    S::Capacity: PlaceCapacity,
{
    fn name(&self) -> &'static str {
        "net-p-invariant"
    }

    fn prove_net(
        &self,
        net: &Net<S>,
        initial: &Marking<S::Token>,
        prop: &StructuralProperty,
    ) -> StructuralVerdict {
        let flows = match p_semiflows(net, self.limits) {
            Ok(f) => f,
            Err(err) => {
                return StructuralVerdict::Inconclusive {
                    reason: err.to_string(),
                };
            }
        };

        match prop {
            StructuralProperty::MutualExclusion { p1, p2 } => {
                if p1 == p2 {
                    return StructuralVerdict::Inconclusive {
                        reason: "mutual exclusion requires two distinct places".to_string(),
                    };
                }
                for flow in &flows {
                    if p_invariant_status(net, flow, initial) != InvariantStatus::Holds {
                        continue;
                    }
                    let Some(total) = flow.weighted_sum(initial) else {
                        continue;
                    };
                    let y1 = u128::from(flow.coefficient(*p1));
                    let y2 = u128::from(flow.coefficient(*p2));
                    if y1 > 0 && y2 > 0 && y1.saturating_add(y2) > total {
                        return StructuralVerdict::Proven {
                            detail: format!(
                                "P-invariant proves y[p{}] ({y1}) + y[p{}] ({y2}) > y^T M0 ({total})",
                                p1.index(),
                                p2.index()
                            ),
                        };
                    }
                }
                StructuralVerdict::Inconclusive {
                    reason: "no holding P-invariant excludes simultaneous marking".to_string(),
                }
            }
            StructuralProperty::PlaceUnreachable { place } => {
                for flow in &flows {
                    if p_invariant_status(net, flow, initial) != InvariantStatus::Holds {
                        continue;
                    }
                    let Some(total) = flow.weighted_sum(initial) else {
                        continue;
                    };
                    let yp = u128::from(flow.coefficient(*place));
                    if yp > total {
                        return StructuralVerdict::Proven {
                            detail: format!(
                                "P-invariant proves y[p{}] ({yp}) > y^T M0 ({total})",
                                place.index()
                            ),
                        };
                    }
                }
                StructuralVerdict::Inconclusive {
                    reason: "no holding P-invariant proves place unreachable".to_string(),
                }
            }
            StructuralProperty::DeadlockFreedom => StructuralVerdict::Inconclusive {
                reason: "P-invariants alone do not prove deadlock freedom; use a Siphon/Trap prover"
                    .to_string(),
            },
        }
    }
}
