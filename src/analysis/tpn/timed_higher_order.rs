//! Joint dense-time and higher-order (DPN / numeric-token CPN) state-class reachability.
//!
//! [`TimedHigherOrderSpace`] pairs a [`HigherOrderNetView`] with a canonical DBM
//! `FiringDomain` keyed by binding-level [`FiredMode`] instances. When a model
//! uses no color or data bindings, each `FiredMode` reduces to its bare
//! `TransitionId`, matching classical Merlin-Farber single-server TPN semantics
//! exactly while preserving `Data`, `Color`, `Broadcast`, and bounded capacities.

use std::fmt;

use crate::analysis::{
    AnalysisConfig, ReachabilityGraph, TransitionSystem, explore_ts,
};
use crate::net::{Interval, TransitionId, TransitionTiming};
use crate::universal::exec_hlpn::{
    FiredMode, HigherOrderConfig, HigherOrderDiagnostics, HigherOrderError, HigherOrderNetView,
    HigherOrderState,
};
use crate::universal::lpn::UniversalModel;

use super::dbm::Overflow;
use super::reachability::NewlyEnabled;
use super::state_class::{FiringDomain, TimedStateClass};

/// A dense-time higher-order state class pairing [`HigherOrderState`] with
/// binding-level DBM clocks keyed by [`FiredMode`].
pub type HigherOrderStateClass = TimedStateClass<HigherOrderState, FiredMode>;

/// Error returned when initializing or exploring a [`TimedHigherOrderSpace`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TimedHigherOrderError {
    HigherOrder(HigherOrderError),
    Overflow(Overflow),
}

impl fmt::Display for TimedHigherOrderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HigherOrder(err) => write!(f, "{err}"),
            Self::Overflow(_) => write!(f, "dense-time DBM bound overflow"),
        }
    }
}

impl std::error::Error for TimedHigherOrderError {}

impl From<HigherOrderError> for TimedHigherOrderError {
    fn from(err: HigherOrderError) -> Self {
        Self::HigherOrder(err)
    }
}

impl From<Overflow> for TimedHigherOrderError {
    fn from(err: Overflow) -> Self {
        Self::Overflow(err)
    }
}

/// Action-generic [`TransitionSystem`] combining dense-time DBM firing domains
/// with native P/T, DPN, and numeric-token CPN execution semantics.
///
/// Static untimed preemption priority is always disabled inside this adapter
/// because untimed priority cannot preempt dense-time interval feasibility.
pub struct TimedHigherOrderSpace<'a, PL = String, TL = String, PE = (), TE = (), AE = ()> {
    model: &'a UniversalModel<PL, TL, PE, TE, AE>,
    view: HigherOrderNetView<'a, PL, TL, PE, TE, AE>,
    newly_enabled: NewlyEnabled,
}

impl<'a, PL, TL, PE, TE, AE> TimedHigherOrderSpace<'a, PL, TL, PE, TE, AE> {
    /// Validate `model` and construct a joint timed higher-order adapter.
    pub fn new(
        model: &'a UniversalModel<PL, TL, PE, TE, AE>,
        mut ho_config: HigherOrderConfig,
        newly_enabled: NewlyEnabled,
    ) -> Result<Self, HigherOrderError> {
        ho_config.enforce_priority = false;
        let view = HigherOrderNetView::new(model, ho_config)?;
        Ok(Self {
            model,
            view,
            newly_enabled,
        })
    }

    fn interval_of(&self, t: TransitionId) -> Interval {
        self.model
            .net
            .transition(t)
            .map_or_else(|| Interval::unbounded(0), |tr| tr.timing.firing_interval())
    }

    fn canonical_enabled(&self, state: &HigherOrderState) -> Vec<FiredMode> {
        let mut modes = self.view.enabled_actions(state);
        modes.sort();
        modes.dedup();
        modes
    }

    /// Build the initial canonical [`HigherOrderStateClass`] from `model`.
    pub fn initial_class(&self) -> Result<HigherOrderStateClass, TimedHigherOrderError> {
        let state = HigherOrderState::from_model(self.model)?;
        let vars = self.canonical_enabled(&state);
        let domain = FiringDomain::initial(vars, |mode| self.interval_of(mode.transition))?;
        Ok(TimedStateClass::new(state, domain))
    }

    /// Whether binding-level instance `mode` can fire earliest from `class`.
    pub fn is_firable(&self, class: &HigherOrderStateClass, mode: &FiredMode) -> bool {
        class.domain.is_firable(mode)
    }

    /// Return accumulated soundness diagnostics from the underlying view.
    pub fn diagnostics(&self) -> HigherOrderDiagnostics {
        self.view.diagnostics()
    }
}

impl<PL, TL, PE, TE, AE> TransitionSystem for TimedHigherOrderSpace<'_, PL, TL, PE, TE, AE> {
    type State = HigherOrderStateClass;
    type Action = FiredMode;

    fn enabled_actions(&self, class: &Self::State) -> Vec<Self::Action> {
        class
            .instances()
            .iter()
            .filter(|mode| self.is_firable(class, mode))
            .cloned()
            .collect()
    }

    fn fire_action(&self, class: &Self::State, mode: &Self::Action) -> Option<Self::State> {
        let (fired_col, d_f) = class.domain.firable_zone(mode)?;
        let next_state = self.view.fire_action(&class.state, mode)?;
        let next_vars = self.canonical_enabled(&next_state);

        let mid_state = match self.newly_enabled {
            NewlyEnabled::Intermediate => self.view.consume_only(&class.state, mode),
            NewlyEnabled::Atomic => None,
        };

        let mut origins: Vec<Option<usize>> = Vec::with_capacity(next_vars.len());
        for u in &next_vars {
            if u == mode {
                // The fired binding instance always resets its clock if re-enabled.
                origins.push(None);
                continue;
            }
            let Some(old_col) = class.domain.column_of(u) else {
                origins.push(None);
                continue;
            };
            let persisted = match self.newly_enabled {
                NewlyEnabled::Atomic => true,
                NewlyEnabled::Intermediate => mid_state
                    .as_ref()
                    .is_some_and(|mid| self.view.fire_action(mid, u).is_some()),
            };
            origins.push(persisted.then_some(old_col));
        }

        let domain = FiringDomain::advance(&d_f, fired_col, next_vars, &origins, |u| {
            self.interval_of(u.transition)
        })?;
        Some(TimedStateClass::new(next_state, domain))
    }
}

impl<PL, TL, PE, TE, AE> crate::analysis::ObservableTransitionSystem
    for TimedHigherOrderSpace<'_, PL, TL, PE, TE, AE>
{
    type Event = crate::analysis::StepDiagnostic;

    fn fire_observed<O: crate::analysis::StepObserver<Self::Event>>(
        &self,
        state: &Self::State,
        action: &Self::Action,
        observer: &mut O,
    ) -> Option<Self::State> {
        if !self.is_firable(state, action) {
            return None;
        }
        let next = self.fire_action(state, action);
        if next.is_none() {
            observer.on_event(crate::analysis::StepDiagnostic::TimedOverflow {
                transition: action.transition,
            });
        }
        next
    }
}

/// Explore the joint dense-time + higher-order state-class graph of `model`
/// using any pluggable [`StateExplorer`](crate::analysis::StateExplorer).
pub fn timed_higher_order_graph_with<'a, PL, TL, PE, TE, AE, E>(
    model: &'a UniversalModel<PL, TL, PE, TE, AE>,
    ho: HigherOrderConfig,
    newly_enabled: NewlyEnabled,
    explorer: &E,
) -> Result<Result<E::Graph, E::Error>, TimedHigherOrderError>
where
    E: crate::analysis::StateExplorer<TimedHigherOrderSpace<'a, PL, TL, PE, TE, AE>>,
{
    let space = TimedHigherOrderSpace::new(model, ho, newly_enabled)?;
    let initial = space.initial_class()?;
    Ok(explorer.explore(&space, initial))
}

/// Explore the joint dense-time + higher-order state-class graph of `model`.
pub fn timed_higher_order_graph<PL, TL, PE, TE, AE>(
    model: &UniversalModel<PL, TL, PE, TE, AE>,
    analysis: &AnalysisConfig,
    ho: HigherOrderConfig,
    newly_enabled: NewlyEnabled,
) -> Result<ReachabilityGraph<HigherOrderStateClass, FiredMode>, TimedHigherOrderError> {
    let space = TimedHigherOrderSpace::new(model, ho, newly_enabled)?;
    let initial = space.initial_class()?;
    let mut graph = explore_ts(&space, initial, analysis);
    if space.diagnostics().binding_cap_hit {
        graph.truncated = true;
    }
    Ok(graph)
}

impl<PL, TL, PE, TE, AE> UniversalModel<PL, TL, PE, TE, AE> {
    /// Explore this model with joint dense-time DBM and higher-order (DPN /
    /// numeric-token CPN) semantics under binding-level clocks.
    pub fn explore_timed_higher_order(
        &self,
        analysis: &AnalysisConfig,
        ho: HigherOrderConfig,
        newly_enabled: NewlyEnabled,
    ) -> Result<ReachabilityGraph<HigherOrderStateClass, FiredMode>, TimedHigherOrderError> {
        timed_higher_order_graph(self, analysis, ho, newly_enabled)
    }
}
