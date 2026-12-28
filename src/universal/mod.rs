//! Universal Petri-net intermediate representation (LPN, GTSPN, and CPN/HLPN
//! profiles with explicit degradation ledger, codecs, and backend traits).
//!
//! [`UniversalModel`] hosts a single [`UniversalNet`] graph tagged with a
//! composable [`UnipnProfile`], an optional [`DataStoreSpec`], and an explicit
//! [`DegradationReport`]. Rather than shipping separate frontend net types,
//! every Petri-net family is expressed as a profile slice over this one model:
//!
//! - ordinary Place/Transition nets (`Pt`);
//! - extended arc directions (`Read`, `Inhibitor`, `Reset`, `Broadcast`);
//! - semantic labels and concurrency roles (`Labeled`);
//! - static transition preemption priorities (`Priority` via [`PriorityView`]);
//! - dense-time firing intervals, clock policies, arc age intervals, and
//!   stochastic delay distributions (`Time`, `ArcTime`, `Stochastic`);
//! - token color sorts, colored arc expressions, guards, updates, scope drops,
//!   havoc sets, and initial variable/token stores (`Color`, `Data`).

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

pub use backend::{
    BackendResult, BackendTraceStep, BackendVerdict, BuiltinLpnBackend, PnBackend, QuerySpec,
};
pub use exec_hlpn::{
    BuiltinHigherOrderBackend, DomainOverflowPolicy, FiredMode, HigherOrderConfig,
    HigherOrderDiagnostics, HigherOrderError, HigherOrderNetView, HigherOrderState,
};
pub use codec::{
    CodecError, ExternalCodec, IdMap, UNIPN_MODEL_SCHEMA, UNIPN_REPORT_SCHEMA, UnipnJsonEnvelope,
    UnipnReportEnvelope,
};
pub use expr::{
    BoolExpr, CmpOp, ConcreteVal, DataVal, Expr, GuardResult, Op, Val, VarUpdate, eval_expr,
    eval_expr_with_params, eval_guard, eval_guard_with_params,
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
    CapacityPolicy, ExecutionMode, GenericUniversalBuilder, NodeLabel, PlaceRoleTag,
    TransitionRoleFlags, UniversalArc, UniversalBuilder, UniversalModel, UniversalNet,
    UniversalPlace, UniversalTransition,
};
pub use param::{InstantiationError, ParamDecl, ParamSpec, TokenInit, value_matches_sort};
pub use profile::{
    ApproximationKind, DegradationEntry, DegradationReport, ProfileFlag, UnipnProfile,
};
pub use semantics::PriorityView;
pub use validate::ValidationError;

/// Hint marker kept empty; callers select codecs by type or format id.
pub use codec::ExternalCodec as ExternalFormatHint;
