//! Universal Petri-net intermediate representation (LPN, GTSPN, and CPN/HLPN
//! profiles over [`UniversalSchema`] with explicit degradation ledger, codecs,
//! and backend traits).

pub mod backend;
pub mod codec;
pub mod convert;
pub mod exec_hlpn;
pub mod expr;
pub mod formats;
pub mod gtspn;
pub mod hlpn;
pub mod interval;
pub mod lpn;
pub mod param;
pub mod profile;
pub mod semantics;
pub mod validate;

pub use crate::net::{BoundedCapacity, CapacityPolicy, NodeLabel, PriorityView};
pub use backend::{
    BackendResult, BackendTraceStep, BackendVerdict, BuiltinLpnBackend, PnBackend, QuerySpec,
};
pub use codec::{
    CodecError, ExternalCodec, IdMap, UNIPN_MODEL_SCHEMA, UNIPN_REPORT_SCHEMA, UnipnJsonEnvelope,
    UnipnReportEnvelope,
};
pub use exec_hlpn::{
    BuiltinHigherOrderBackend, DomainOverflowPolicy, FiredMode, HigherOrderConfig,
    HigherOrderDiagnostics, HigherOrderError, HigherOrderNetView, HigherOrderState,
};
pub use expr::{
    BoolExpr, CmpOp, ConcreteVal, DataVal, EvalContext, Expr, GuardResult, Op, Val, VarUpdate,
    eval_expr, eval_expr_with_params, eval_guard, eval_guard_with_params,
};
#[cfg(feature = "json")]
pub use formats::JsonCodec;
pub use formats::{LolaCodec, OrisCodec, PnmlCodec, RomeoCodec, TapaalCodec, TinaCodec};
pub use gtspn::{ArcTiming, ClockPolicy, Distribution, DistributionError, TimingSpec};
pub use hlpn::{
    ArcDataSpec, ColorSort, DataStoreSpec, InputArcTerm, TokenOutputTerm, TokenPattern,
    TransitionDataSpec,
};
pub use interval::{Interval, IntervalError, ParamInterval, SymEndpoint, UpperBound};
pub use lpn::{
    ExecutionMode, GenericUniversalBuilder, LiftToUniversal, UniversalArc, UniversalArcExt,
    UniversalBuilder, UniversalModel, UniversalNet, UniversalPlace, UniversalPlaceExt,
    UniversalSchema, UniversalTransition, UniversalTransitionExt,
};
pub use param::{InstantiationError, ParamDecl, ParamSpec, TokenInit, value_matches_sort};
pub use profile::{
    ApproximationKind, DegradationEntry, DegradationReport, ProfileFlag, UnipnProfile,
};
pub use validate::ValidationError;

/// Hint marker alias for external codec implementations.
pub use codec::ExternalCodec as ExternalFormatHint;
