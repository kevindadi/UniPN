//! UniPN — a pure schema-generic intermediate-layer Petri-net library.
//!
//! # Architecture
//!
//! - [`net`] — Layer 0 schema-generic graph core: [`NetSchema`],
//!   [`define_net_schema!`], [`Net<S>`], [`Place<S>`], [`Transition<S>`],
//!   [`Arc<S>`], six [`ArcDir`] semantics (including `Reset` and `Broadcast`),
//!   generic [`Interval<T>`], mathematical capability traits
//!   ([`PlaceCapacity`], [`TransitionPriority`], [`TransitionTiming`],
//!   [`GuardPredicate`], [`StateUpdater`]), [`StatefulNet`], [`PriorityView`],
//!   [`Marking`], [`IncidenceMatrix`], [`NetBuilder`], and [`Labeled`] /
//!   [`NodeLabel`].
//! - [`universal`] — Layer 1 & 2 interchangeable IR ([`UniversalSchema`],
//!   [`UniversalModel`], [`UnipnProfile`], [`DegradationReport`], codecs,
//!   solver backends, and higher-order / parametric execution).
//! - [`analysis`] — Layer 3 schema-agnostic analysis engines: reachability
//!   exploration, Ample-set POR, Farkas P-/T-semiflow invariants, CTL/fair-LTL
//!   model checking, stuttering refinement, generic [`ObligationSpec`] /
//!   [`FairnessAttribution`] checking, structural LP state-equation pruning,
//!   and (under feature `timed`) dense-time DBM state-class analysis.
//!
//! Runtime dependencies are strictly limited to `serde`.

pub mod analysis;
pub mod net;
pub mod universal;

#[cfg(feature = "timed")]
pub use analysis::tpn::{
    HigherOrderStateClass, TimedHigherOrderError, TimedHigherOrderSpace, TimedStateClass,
    state_class_graph_with, timed_higher_order_graph, timed_higher_order_graph_with,
};
pub use analysis::{
    ActionAtomEvaluator, ActionTransition, AmpleSelection, AmpleSelector, AnalysisConfig,
    AtomEvaluator, BidirStateGraph, BoundAction, BuiltinCtlChecker, BuiltinExplorer,
    BuiltinLtlChecker, BuiltinPastLtlChecker, CapacityClampEvent, Counterexample, CtlChecker,
    CtlFormula, DataVarIndependence, DivergenceWitness, DuplicateSilentNetTransitionRule,
    DuplicateSilentTransitionRule, FairnessAttribution, FairnessConstraint, FairnessExpr,
    FiringStep, FnAtomEvaluator, FnStepAtomEvaluator, FnStopCondition, IdentityReducer,
    IndependenceAmpleSelector, IndependenceRelation, LassoTrace, LinearConstraint, LinearOptDir,
    LinearProgram, LinearSense, LinearSolution, LinearSolver, LinearVarSpec, LtlChecker,
    LtlFormula, ModelReducer, ModelReduction, NetLike, NetPInvariantProver, NetReducer,
    NetReductionPipeline, NetReductionRule, NetStructuralProver, NeverStop, NoFairnessAttribution,
    ObligationReport, ObligationSpec, ObligationViolation, ObservableTransitionSystem,
    PInvariantProver, PastLtlChecker, PastLtlFormula, PorActionSig, PorExplorer, PorGraph,
    PorPreservation, PorSystem, PreservedSet, PriorityIndependence, PropertyViolation,
    ReachabilityGraph, ReductionOutput, ReductionPipeline, ReductionRule, SccDecomposition,
    SearchStrategy, Semantics, StateEquationVerdict, StateExplorer, StateGraph, StepDiagnostic,
    StepObserver, StopCondition, StructuralArcIndependence, StructuralProperty, StructuralProver,
    StructuralVerdict, StutteringResult, StutteringWitness, TemporalCheckResult, TemporalError,
    TimedAction, TransitionSystem, UnionIndependence, WeightedAction, check_ctl, check_ctl_graph,
    check_ltl, check_ltl_graph, check_net_refinement, check_net_state_equation_reachability,
    check_obligations, check_obligations_graph, check_state_equation_reachability,
    check_stuttering_refinement, compute_sccs_in, conflict_sets, explain_ctl, explain_ltl, explore,
    explore_por, explore_ts, explore_ts_with_stop, find_deadlocks, find_deadlocks_in,
    select_ample_indices, unfired_transitions, unfired_transitions_in,
};
pub use net::{
    Arc, ArcDir, BoundedCapacity, CapacityPolicy, CountMarkingMut, CountMarkingView, FnGuard,
    FnUpdater, GuardPredicate, GuardVerdict, GuardedSchema, Incidence, IncidenceMatrix, Interval,
    IntervalError, Labeled, LabeledSchema, Marking, Net, NetBuilder, NetSchema, NodeLabel, Place,
    PlaceCapacity, PlaceId, PlaceTokens, PriorityTimedSchema, PriorityView, PtSchema, State,
    StateUpdater, StatefulNet, TokenAlgebra, TokenBag, TokenStore, Transition, TransitionId,
    TransitionPriority, TransitionTiming, UpperBound, VariableAccess, canonical,
};
#[cfg(feature = "json")]
pub use universal::JsonCodec;
pub use universal::{
    ApproximationKind, ArcDataSpec, ArcTiming, BackendResult, BackendTraceStep, BackendVerdict,
    BoolExpr, BuiltinHigherOrderBackend, BuiltinLpnBackend, ClockPolicy, CmpOp, CodecError,
    ColorSort, ConcreteVal, DataStoreSpec, DataVal, DegradationEntry, DegradationReport,
    Distribution, DistributionError, DomainOverflowPolicy, EvalContext, ExecutionMode, Expr,
    ExternalCodec, ExternalFormatHint, FiredMode, GenericUniversalBuilder, GuardResult,
    HigherOrderConfig, HigherOrderDiagnostics, HigherOrderError, HigherOrderNetView,
    HigherOrderState, IdMap, InputArcTerm, InstantiationError, LiftToUniversal, LolaCodec, Op, OrisCodec, ParamDecl,
    ParamInterval, ParamSpec, PnBackend, PnmlCodec, ProfileFlag, QuerySpec, RomeoCodec,
    SymEndpoint, TapaalCodec, TinaCodec, TimingSpec, TokenInit, TokenOutputTerm, TokenPattern,
    TransitionDataSpec, UNIPN_MODEL_SCHEMA, UNIPN_REPORT_SCHEMA, UnipnJsonEnvelope, UnipnProfile,
    UnipnReportEnvelope, UniversalArc, UniversalArcExt, UniversalBuilder, UniversalModel,
    UniversalNet, UniversalPlace, UniversalPlaceExt, UniversalSchema, UniversalTransition,
    UniversalTransitionExt, Val, ValidationError, VarUpdate, eval_expr, eval_expr_with_params,
    eval_guard, eval_guard_with_params, value_matches_sort,
};
