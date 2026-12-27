//! Universal Petri-net superclass core (LPN profile and degradation ledger).
//!
//! [`UniversalModel`] hosts a single [`UniversalNet`] graph tagged with a
//! composable [`UnipnProfile`] and an explicit [`DegradationReport`]. This
//! module implements the discrete LPN superclass:
//!
//! - ordinary Place/Transition nets (`Pt`);
//! - extended arc directions (`Read`, `Inhibitor`, `Reset`, `Broadcast`);
//! - semantic labels and concurrency roles (`Labeled`);
//! - static transition preemption priorities (`Priority` via [`PriorityView`]).
//!
//! Higher families (timed/stochastic GTSPN and colored/data CPN/HLPN) reserve
//! their [`ProfileFlag`] bits here and build directly on top of this core.

pub mod convert;
pub mod lpn;
pub mod profile;
pub mod semantics;

pub use lpn::{
    CapacityPolicy, PlaceRoleTag, TransitionRoleFlags, UniversalArc, UniversalBuilder,
    UniversalModel, UniversalNet, UniversalPlace, UniversalTransition,
};
pub use profile::{
    ApproximationKind, DegradationEntry, DegradationReport, ProfileFlag, UnipnProfile,
};
pub use semantics::PriorityView;
