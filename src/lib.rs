//! UniPN — a pure intermediate-layer Petri-net library.
//!
//! UniPN provides a single net-agnostic representation ([`UniversalModel`] over
//! [`net::Net`]) with composable [`UnipnProfile`] flags, explicit
//! [`DegradationReport`] tracking, bidirectional external format codecs,
//! pluggable solver backend traits, and shared analysis engines. It
//! intentionally ships **no** tool-specific Petri-net frontends (no dedicated
//! P/T, CVN, HLN, PTPN, TPN, or labeled wrapper types).
//!
//! # Modules
//!
//! - [`net`] — Layer 0 generic graph core: [`Place`], [`Transition`], [`Arc`],
//!   six [`ArcDir`] semantics (including `Reset` and `Broadcast`), [`Marking`],
//!   [`IncidenceMatrix`], [`NetBuilder`], and role/label traits.
//! - [`universal`] — Layer 1 & 2 intermediate model and interoperability:
//!   [`UnipnProfile`], [`UniversalModel`], [`Interval`], [`DataVal`],
//!   [`TimingSpec`], [`Distribution`], explicit forgetful functors
//!   (`forget_*` / `to_timed_skeleton`), [`ExternalCodec`] (PNML, Tina, LoLA,
//!   Romeo, TAPAAL, ORIS), and [`PnBackend`] / [`BuiltinLpnBackend`].
//! - [`analysis`] — Layer 3 net-agnostic analysis engines: reachability
//!   exploration, Ample-set POR, Farkas P-/T-semiflow invariants, CTL/fair-LTL
//!   model checking, stuttering refinement, generic [`ObligationStateView`]
//!   checking, and (under feature `timed`) dense-time DBM state-class analysis.
//!
//! Runtime dependencies are strictly limited to `serde`.

pub mod analysis;
pub mod net;
pub mod universal;

pub use analysis::{
    ActionAtomEvaluator, ActionTransition, AmpleSelection, AmpleSelector, AnalysisConfig,
    AtomEvaluator, BidirStateGraph, BoundAction, BugKind, BuiltinCtlChecker, BuiltinExplorer,
    BuiltinLtlChecker, BuiltinPastLtlChecker, CapacityClampEvent, Counterexample, CtlChecker,
    CtlFormula, DataVarIndependence, DivergenceWitness, DuplicateSilentTransitionRule,
    FairnessConstraint, FairnessExpr, FiringStep, FnAtomEvaluator, FnStepAtomEvaluator,
    FnStopCondition, IdentityReducer, IndependenceAmpleSelector, IndependenceRelation, LassoTrace,
    LinearConstraint, LinearOptDir, LinearProgram, LinearSense, LinearSolution, LinearSolver,
    LinearVarSpec, LtlChecker, LtlFormula, ModelReducer, ModelReduction, NetLike, NetReducer,
    NeverStop, ObligationReport, ObligationStateView, ObligationViolation,
    ObservableTransitionSystem, PInvariantProver, PastLtlChecker, PastLtlFormula, PorActionSig,
    PorExplorer, PorGraph, PorPreservation, PorSystem, PreservedSet, PriorityIndependence,
    PropertyViolation, ReachabilityGraph, ReductionOutput, ReductionPipeline, ReductionRule,
    SccDecomposition, SearchStrategy, Semantics, StateEquationVerdict, StateExplorer, StateGraph,
    StepDiagnostic, StepObserver, StopCondition, StructuralArcIndependence, StructuralProperty,
    StructuralProver, StructuralVerdict, StutteringResult, StutteringWitness, TemporalCheckResult,
    TemporalError, TimedAction, TransitionSystem, UnionIndependence, WeightedAction, check_ctl,
    check_ctl_graph, check_ltl, check_ltl_graph, check_net_refinement, check_obligations_graph,
    check_state_equation_reachability, check_stuttering_refinement, compute_sccs_in,
    conflict_sets, explain_ctl, explain_ltl, explore, explore_por, explore_ts,
    explore_ts_with_stop, find_deadlocks, find_deadlocks_in, select_ample_indices,
    unfired_transitions, unfired_transitions_in,
};
pub use net::{
    Arc, ArcDir, ControlSub, CountMarkingMut, CountMarkingView, Incidence, IncidenceMatrix,
    Labeled, Marking, Net, NetBuilder, Place, PlaceCapacity, PlaceClass, PlaceId, PlaceRole,
    PlaceTokens, State, TokenAlgebra, TokenBag, TokenStore, Transition, TransitionId,
    TransitionRole, canonical,
};
#[cfg(feature = "timed")]
pub use analysis::tpn::{
    HigherOrderStateClass, TimedHigherOrderError, TimedHigherOrderSpace, TimedStateClass,
    state_class_graph_with, timed_higher_order_graph, timed_higher_order_graph_with,
};
#[cfg(feature = "json")]
pub use universal::JsonCodec;
pub use universal::{
    ApproximationKind, ArcDataSpec, ArcTiming, BackendResult, BackendTraceStep, BackendVerdict,
    BoolExpr, BuiltinHigherOrderBackend, BuiltinLpnBackend, CapacityPolicy, ClockPolicy, CmpOp,
    CodecError, ColorSort, ConcreteVal, DataStoreSpec, DataVal, DegradationEntry,
    DegradationReport, Distribution, DistributionError, DomainOverflowPolicy, ExecutionMode, Expr,
    ExternalCodec, ExternalFormatHint, FiredMode, GenericUniversalBuilder, GuardResult,
    HigherOrderConfig, HigherOrderDiagnostics, HigherOrderError, HigherOrderNetView,
    HigherOrderState, IdMap, InputArcTerm, InstantiationError, Interval, IntervalError, LolaCodec,
    NodeLabel, Op, OrisCodec, ParamDecl, ParamInterval, ParamSpec, PlaceRoleTag, PnBackend,
    PnmlCodec, PriorityView, ProfileFlag, QuerySpec, RomeoCodec, SymEndpoint, TapaalCodec,
    TinaCodec, TimingSpec, TokenInit, TokenOutputTerm, TokenPattern, TransitionDataSpec,
    TransitionRoleFlags, UNIPN_MODEL_SCHEMA, UNIPN_REPORT_SCHEMA, UnipnJsonEnvelope, UnipnProfile,
    UnipnReportEnvelope, UniversalArc, UniversalBuilder, UniversalModel, UniversalNet,
    UniversalPlace, UniversalTransition, UpperBound, Val, ValidationError, VarUpdate, eval_expr,
    eval_expr_with_params, eval_guard, eval_guard_with_params, value_matches_sort,
};
