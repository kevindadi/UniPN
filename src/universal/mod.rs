//! Universal Petri-net superclass core (LPN, GTSPN, and CPN/HLPN profiles with
//! explicit degradation ledger).
//!
//! [`UniversalModel`] hosts a single [`UniversalNet`] graph tagged with a
//! composable [`UnipnProfile`], an optional [`DataStoreSpec`], and an explicit
//! [`DegradationReport`]. This module implements the full superclass product
//! lattice:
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
pub mod formats;
pub mod gtspn;
pub mod hlpn;
pub mod lpn;
pub mod profile;
pub mod semantics;

pub use backend::{
    BackendResult, BackendTraceStep, BackendVerdict, BuiltinLpnBackend, PnBackend, QuerySpec,
};
pub use codec::{CodecError, ExternalCodec, IdMap};
pub use formats::{LolaCodec, OrisCodec, PnmlCodec, RomeoCodec, TapaalCodec, TinaCodec};
pub use gtspn::{
    ArcTiming, ClockPolicy, Distribution, DistributionError, TimingSpec, time_interval_to_interval,
};
pub use hlpn::{ArcDataSpec, ColorSort, DataStoreSpec, TransitionDataSpec};
pub use lpn::{
    CapacityPolicy, PlaceRoleTag, TransitionRoleFlags, UniversalArc, UniversalBuilder,
    UniversalModel, UniversalNet, UniversalPlace, UniversalTransition,
};
pub use profile::{
    ApproximationKind, DegradationEntry, DegradationReport, ProfileFlag, UnipnProfile,
};
pub use semantics::PriorityView;
