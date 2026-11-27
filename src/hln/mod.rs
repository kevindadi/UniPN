//! High-Level Colored Petri Net (`HLN`) — single subnet per function with
//! thread-colored [`ControlToken`] values and symmetry reduction.

pub mod kinds;
pub mod semantics;
pub mod symmetry;
pub mod token;

pub use kinds::{
    HlnArcKind, HlnBuilder, HlnBuilderExtra, HlnNet, HlnPlaceKind, HlnResource, HlnTransition,
    HlnTransitionKind,
};
pub use semantics::explore_hln;
pub use symmetry::{canonicalize_state, state_key};
pub use token::{
    ControlToken, HlnAlloc, HlnFrame, HlnRetAddr, HlnScope, HlnState, HlnVal, LockHoldMode,
    RwState, WaitTag,
};
