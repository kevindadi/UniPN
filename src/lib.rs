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
    ActionTransition, AmpleSelection, AnalysisConfig, AtomEvaluator, BidirStateGraph, BugKind,
    BuiltinCtlChecker, BuiltinExplorer, BuiltinLtlChecker, Counterexample, CtlChecker, CtlFormula,
    DivergenceWitness, FairnessConstraint, FiringStep, FnAtomEvaluator, IdentityReducer,
    LassoTrace, LtlChecker, LtlFormula, ModelReduction, NetLike, NetReducer, ObligationReport,
    ObligationStateView, ObligationViolation, PorActionSig, PorGraph, PorSystem, PreservedSet,
    PropertyViolation, ReachabilityGraph, ReductionOutput, SearchStrategy, Semantics,
    StateExplorer, StateGraph, StutteringResult, StutteringWitness, TemporalCheckResult,
    TemporalError, TransitionSystem, check_ctl, check_ctl_graph, check_ltl, check_ltl_graph,
    check_net_refinement, check_obligations_graph, check_stuttering_refinement, conflict_sets,
    explain_ctl, explain_ltl, explore, explore_por, explore_ts, find_deadlocks, find_deadlocks_in,
    select_ample_indices, unfired_transitions, unfired_transitions_in,
};
pub use net::{
    Arc, ArcDir, ControlSub, Incidence, IncidenceMatrix, Labeled, Marking, Net, NetBuilder, Place,
    PlaceCapacity, PlaceClass, PlaceId, PlaceRole, PlaceTokens, State, TokenBag, Transition,
    TransitionId, TransitionRole, canonical,
};
#[cfg(feature = "timed")]
pub use analysis::tpn::{
    HigherOrderStateClass, TimedHigherOrderError, TimedHigherOrderSpace, TimedStateClass,
    timed_higher_order_graph,
};
#[cfg(feature = "json")]
pub use universal::JsonCodec;
pub use universal::{
    ApproximationKind, ArcDataSpec, ArcTiming, BackendResult, BackendTraceStep, BackendVerdict,
    BoolExpr, BuiltinHigherOrderBackend, BuiltinLpnBackend, CapacityPolicy, ClockPolicy, CmpOp,
    CodecError, ColorSort, ConcreteVal, DataStoreSpec, DataVal, DegradationEntry,
    DegradationReport, Distribution, DistributionError, DomainOverflowPolicy, Expr, ExternalCodec,
    ExternalFormatHint, FiredMode, GenericUniversalBuilder, GuardResult, HigherOrderConfig,
    HigherOrderDiagnostics, HigherOrderError,
    HigherOrderNetView, HigherOrderState, IdMap, InputArcTerm, InstantiationError, Interval,
    IntervalError, LolaCodec, NodeLabel, Op, OrisCodec, ParamDecl, ParamInterval, ParamSpec,
    PlaceRoleTag, PnBackend, PnmlCodec, PriorityView, ProfileFlag, QuerySpec, RomeoCodec,
    SymEndpoint, TapaalCodec, TinaCodec, TimingSpec, TokenInit, TokenOutputTerm, TokenPattern,
    TransitionDataSpec, TransitionRoleFlags, UNIPN_MODEL_SCHEMA, UNIPN_REPORT_SCHEMA,
    UnipnJsonEnvelope, UnipnProfile, UnipnReportEnvelope, UniversalArc, UniversalBuilder,
    UniversalModel, UniversalNet, UniversalPlace, UniversalTransition, UpperBound, Val,
    ValidationError, VarUpdate, eval_expr, eval_expr_with_params, eval_guard,
    eval_guard_with_params, value_matches_sort,
};
