//! Universal Petri-net superclass core (LPN and GTSPN profiles with explicit degradation ledger).
//!
//! [`UniversalModel`] hosts a single [`UniversalNet`] graph tagged with a
//! composable [`UnipnProfile`] and an explicit [`DegradationReport`]. This
//! module implements the discrete LPN superclass together with orthogonal
//! timed/stochastic GTSPN annotations:
//!
//! - ordinary Place/Transition nets (`Pt`);
//! - extended arc directions (`Read`, `Inhibitor`, `Reset`, `Broadcast`);
//! - semantic labels and concurrency roles (`Labeled`);
//! - static transition preemption priorities (`Priority` via [`PriorityView`]);
//! - dense-time firing intervals, clock policies, arc age intervals, and
//!   stochastic delay distributions (`Time`, `ArcTime`, `Stochastic`).
//!
//! Colored/data extensions (CPN/HLPN) reserve their [`ProfileFlag`] bits here
//! and build directly on top of this core.

pub mod convert;
pub mod gtspn;
pub mod lpn;
pub mod profile;
pub mod semantics;

pub use gtspn::{
    ArcTiming, ClockPolicy, Distribution, DistributionError, TimingSpec, time_interval_to_interval,
};
pub use lpn::{
    CapacityPolicy, PlaceRoleTag, TransitionRoleFlags, UniversalArc, UniversalBuilder,
    UniversalModel, UniversalNet, UniversalPlace, UniversalTransition,
};
pub use profile::{
    ApproximationKind, DegradationEntry, DegradationReport, ProfileFlag, UnipnProfile,
};
pub use semantics::PriorityView;
