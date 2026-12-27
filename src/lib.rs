//! UniPN — a generic Petri-net model shared by three frontends.
//!
//! The crate provides a **single** generic model ([`net::Net`]) instantiated by
//! three type aliases:
//!
//! - [`pt::PtNet`] — the ordinary P/T net (ConcBugDect's MIR→PN lowering);
//! - [`timed::TimedNet`] — the priority timed net (PTPN);
//! - [`cvn::CvnNet`] — the colored verification net with guards/updates
//!   (ConcPlanVerify);
//! - [`tpn::TpnNet`] — the dense-time (Merlin–Farber) time Petri net.
//!
//! plus [`labeled::LabeledNet`], a plain P/T net over caller-chosen place and
//! transition labels, for analyzing a labeled net without writing a frontend,
//! and [`universal::UniversalModel`], the profile-tagged LPN superclass core
//! with explicit degradation tracking.
//!
//! Each net differs only in its place/transition/arc *kind* payloads and its
//! own firing semantics; the structure, ids, weights, and marking are shared.
//!
//! # Layout
//!
//! The source tree has three layers:
//!
//! - [`net`] — the generic core: the model itself plus [`net::ids`]
//!   (identifiers), [`net::incidence`] (adjacency / incidence matrix),
//!   [`net::firing`] (the structural firing primitives all three nets share),
//!   [`net::roles`] ([`PlaceRole`] / [`TransitionRole`], the questions an
//!   analysis asks a kind), [`net::labels`] ([`Labeled`] / [`canonical`], the
//!   generic way to ask a node for its classification), [`net::places`]
//!   ([`PlaceClass`] / [`ControlSub`], the place classification P/T and the
//!   CVN share), and [`net::builder`] ([`NetBuilder`], which every frontend
//!   builder aliases);
//! - [`pt`], [`timed`], [`cvn`], [`tpn`], [`labeled`] — one directory per
//!   frontend, each holding its `kinds` (the payloads and net alias) and
//!   `semantics` (its firing), plus whatever else that frontend needs
//!   (`builder`, `expr`, `interval`, `dot`);
//! - [`universal`] — the composable [`UnipnProfile`]-tagged LPN superclass
//!   ([`UniversalNet`] / [`UniversalModel`]), lossless lifts, and explicit
//!   [`DegradationReport`] tracking;
//! - [`analysis`] — the [`NetLike`] firing contract, the generic explorer, the
//!   label-level checks in [`analysis::labels`], and one analysis module per
//!   frontend: [`analysis::pt`], [`analysis::cvn`], and `analysis::timed`
//!   (behind the `timed` feature).
//!
//! A frontend implements [`Semantics`] (`can_fire` + `fire_enabled`) and gets
//! [`NetLike`] for free; the structural half of firing comes from
//! [`net::firing`] and the capacity of a place from [`PlaceCapacity`].
//!
//! P/T and CVN model the same thing at two precisions — a control-flow skeleton
//! over shared resources, with the CVN additionally keeping guards and variable
//! updates — so they answer the same [`PlaceRole`] / [`TransitionRole`]
//! questions and share the deadlock, conflict, and dead-transition definitions
//! that follow from them. They also share the place classification itself:
//! [`PlaceType`] and [`PlaceKind`] are both [`PlaceClass`], differing only in
//! the resource payload. What they do *not* share is the state representation;
//! see `CLAUDE.md` for why.
//!
//! Reading an external file *into* one of these nets is the sibling crate
//! `unipn-transfer` (ConcIR JSON → [`cvn::CvnNet`] today, PNML later). It is
//! separate so this crate depends on `serde` and nothing else.

pub mod analysis;
pub mod cvn;
pub mod hln;
pub mod labeled;
pub mod net;
pub mod pt;
pub mod timed;
pub mod tpn;
pub mod universal;

pub use analysis::{
    AmpleSelection, AnalysisConfig, BugKind, Counterexample, CtlFormula, DivergenceWitness,
    FairnessConstraint, FiringStep, HlnObligationView, LassoTrace, LtlFormula, NetLike,
    ObligationReport, ObligationStateView, ObligationViolation, PorActionSig, PorGraph, PorSystem,
    PropertyViolation, ReachabilityGraph, SearchStrategy, Semantics, StutteringResult,
    StutteringWitness, TemporalCheckResult, check_ctl, check_ctl_graph, check_hln_obligations,
    check_ltl, check_ltl_graph, check_net_refinement, check_obligations_graph,
    check_stuttering_refinement, conflict_sets, explain_ctl, explain_ltl, explore, explore_por,
    find_deadlocks, select_ample_indices, unfired_transitions,
};
pub use cvn::expr::{BoolExpr, CmpOp, ConcreteVal, Expr, Op, Val, VarUpdate};
pub use cvn::{
    CvnArcKind, CvnBuilder, CvnExtra, CvnNet, CvnState, CvnTransition, PlaceKind, ResourceType,
    TransitionKind, VarStore,
};
pub use hln::{
    ControlToken, HlnAlloc, HlnArcKind, HlnBuilder, HlnFrame, HlnNet, HlnPlaceKind, HlnResource,
    HlnRetAddr, HlnScope, HlnState, HlnTransition, HlnTransitionKind, HlnVal, LockHoldMode,
    RwState, WaitTag, canonicalize_state, explore_hln, state_key,
};
pub use labeled::{LabeledBuilder, LabeledNet, Tag};
pub use net::{
    Arc, ArcDir, ControlSub, Incidence, IncidenceMatrix, Labeled, Marking, Net, NetBuilder, Place,
    PlaceCapacity, PlaceClass, PlaceId, PlaceRole, State, Transition, TransitionId, TransitionRole,
    canonical,
};
pub use pt::{
    AliasId, AtomicOrdering, PlaceType, PtBuilder, PtNet, PtPlaceKind, PtTransitionKind,
    TransitionType, UnsafeOp, marking,
};
pub use timed::{
    CONTROL_TRANSITION_CORE, INF, TimeInterval, TimedBuilder, TimedExtra, TimedNet, TimedPlaceKind,
    TimedState, TimedTransitionKind,
};
pub use tpn::{Interval, IntervalError, TpnBuilder, TpnNet, TpnTransition, UpperBound};
pub use universal::{
    ApproximationKind, ArcDataSpec, ArcTiming, BackendResult, BackendTraceStep, BackendVerdict,
    BuiltinLpnBackend, CapacityPolicy, ClockPolicy, CodecError, ColorSort, DataStoreSpec,
    DegradationEntry, DegradationReport, Distribution, DistributionError, ExternalCodec, IdMap,
    LolaCodec, OrisCodec, PlaceRoleTag, PnBackend, PnmlCodec, PriorityView, ProfileFlag, QuerySpec,
    RomeoCodec, TapaalCodec, TinaCodec, TimingSpec, TransitionDataSpec, TransitionRoleFlags,
    UnipnProfile, UniversalArc, UniversalBuilder, UniversalModel, UniversalNet, UniversalPlace,
    UniversalTransition, time_interval_to_interval,
};
