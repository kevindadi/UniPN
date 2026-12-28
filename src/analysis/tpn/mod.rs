//! Dense-time (Merlin–Farber) time Petri net analysis: state-class reachability.
//!
//! The state-class graph (SCG) of Berthomieu–Menasche is built over a
//! difference bound matrix that keeps open/closed endpoints distinct (see
//! [`dbm`]). The analysis operates directly on
//! [`UniversalNet`](crate::universal::UniversalNet) and is compiled only with
//! the `timed` feature.
//!
//! # What the SCG preserves
//!
//! No extrapolation is performed: unbounded nets are explored until
//! `max_states` is reached and the graph is then flagged `truncated`. The SCG
//! preserves the set of *reachable markings* and the set of *untimed firing
//! sequences* (every firing sequence of the timed net is a firing sequence of
//! its untimed skeleton, and the SCG keeps exactly those that are feasible in
//! time). What it does **not** preserve is CTL and state-level timed questions
//! (whether a *specific* timed state `(M, ν)` is reachable) — those need the
//! strong state class graph (SSCG), which is out of scope here.
//!
//! # Discretization (Popova-Zeugmann)
//!
//! For nets whose intervals are closed with integer endpoints, the reachable
//! markings under dense time equal those under integer time. This is the
//! discretization of L. Popova-Zeugmann (see "Time Petri nets state space
//! reduction using dynamic programming", Control and Cybernetics 35(3), 2006,
//! and the earlier "essential states" papers), stated there for the classical
//! TPN semantics — the intermediate memory policy. Callers compare
//! integer-time oracles against the SCG for the Intermediate rule and may also
//! evaluate the Atomic rule empirically.

pub mod dbm;
pub mod reachability;
pub mod state_class;
pub mod timed_higher_order;

pub use dbm::{Bound, Dbm, Overflow};
pub use reachability::{
    DisablingPolicy, FiringPolicy, MultiServerConfig, NewlyEnabled, Servers, StateClassSpace,
    TpnSemantics, state_class_graph, state_class_graph_with,
};
pub use state_class::{InstanceKey, StateClass, TimedStateClass};
pub use timed_higher_order::{
    HigherOrderStateClass, TimedHigherOrderError, TimedHigherOrderSpace, timed_higher_order_graph,
    timed_higher_order_graph_with,
};
