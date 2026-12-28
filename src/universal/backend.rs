//! External solver backend traits and built-in sound LPN verifier.
//!
//! [`PnBackend`] abstracts verification engines (both UniPN's built-in
//! explorers and external drivers for Romeo, ORIS, Tina, or LoLA). Results
//! carry a [`DegradationReport`] and an optional firing witness whose external
//! identifiers map back to [`TransitionId`] via
//! [`BackendResult::resolve_witness_ids`].

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisConfig, find_deadlocks};
use crate::net::{CountMarkingView, NodeLabel, PlaceId, TransitionId};

use super::codec::IdMap;
use super::lpn::UniversalModel;
use super::profile::{ApproximationKind, DegradationReport, ProfileFlag, UnipnProfile};

/// Verification query submitted to a [`PnBackend`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuerySpec {
    /// Whether no reachable deadlock state exists (treats any blocked state as a deadlock).
    DeadlockFreedom,
    /// Whether every reachable blocked state has all populated places inside
    /// `allowed_places` (generalizes workflow-net proper termination, halting
    /// states, and idle resource pools without embedding domain roles in the net).
    ///
    /// A blocked empty marking (zero tokens in every place) has no tokens
    /// outside `allowed_places` and satisfies this query; use
    /// [`QuerySpec::DeadlockFreedom`] to treat every blocked state (including
    /// empty markings) as a deadlock.
    DeadlockFreedomOutside { allowed_places: BTreeSet<PlaceId> },
    /// Compute or verify a token bound for `place`.
    PlaceBound { place: PlaceId },
    /// Whether a reachable marking covers at least `required_tokens`.
    ReachableMarking {
        required_tokens: BTreeMap<PlaceId, usize>,
    },
    /// Computation Tree Logic query text.
    Ctl { formula: String },
    /// Linear Temporal Logic query text.
    Ltl { formula: String },
    /// Time-bounded reachability query (for TPN / timed higher-order solvers).
    BoundedReachability {
        required_tokens: BTreeMap<PlaceId, usize>,
        max_time: u64,
    },
    /// Steady-state expected token count / probability query (for GTSPN solvers).
    SteadyState { place: PlaceId },
    /// Transient probability query over a time horizon (for GTSPN solvers).
    TransientProb { place: PlaceId, time_horizon: String },
    /// Parameter synthesis query (for parametric Petri-net solvers).
    ParamSynthesis { target: String },
    /// Backend-specific raw query payload.
    Raw { language: String, query: String },
}

/// Verdict returned by a [`PnBackend`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BackendVerdict {
    /// Property holds soundly for the requested model.
    Satisfied,
    /// Property is soundly refuted (see `witness` when available).
    Violated,
    /// Verification was inconclusive due to truncation or unsound approximation.
    Unknown,
    /// The backend does not support this query kind or target.
    Unsupported,
}

/// One step in a backend counterexample or reachability witness trace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendTraceStep {
    /// Resolved UniPN transition ID, if mapped.
    pub transition: Option<TransitionId>,
    /// Transition identifier reported by the backend.
    pub external_id: String,
    /// Optional timing delay text emitted by timed/stochastic backends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<String>,
}

/// Result returned by [`PnBackend::verify`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendResult {
    pub backend: String,
    pub verdict: BackendVerdict,
    pub witness: Vec<BackendTraceStep>,
    pub degradations: DegradationReport,
    pub summary: String,
}

impl BackendResult {
    /// Resolve missing `transition` IDs in `self.witness` using `id_map`.
    pub fn resolve_witness_ids(&mut self, id_map: &IdMap) {
        for step in &mut self.witness {
            if step.transition.is_none() {
                step.transition = id_map.transition_id(&step.external_id);
            }
        }
    }
}

/// Uniform verification contract implemented by built-in and external solvers.
pub trait PnBackend {
    /// Canonical backend identifier.
    fn backend_id(&self) -> &'static str;

    /// Feature profile flags handled natively by this backend.
    fn supported_profiles(&self) -> UnipnProfile;

    /// Verify `query` on `model`.
    fn verify(&self, model: &UniversalModel, query: &QuerySpec) -> BackendResult;

    /// Verify `query` on a custom-labeled/extended [`UniversalModel`]. Defaults
    /// to projecting labels via [`UniversalModel::erase_labels`]; built-in
    /// backends override this for zero-copy verification.
    fn verify_labeled<PL: Clone + NodeLabel, TL: Clone + NodeLabel, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
    ) -> BackendResult
    where
        Self: Sized,
    {
        self.verify(&model.erase_labels(), query)
    }
}

/// Built-in discrete LPN verification backend backed by UniPN's explorer.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuiltinLpnBackend {
    pub config: AnalysisConfig,
}

impl BuiltinLpnBackend {
    /// Construct a built-in backend with the given exploration `config`.
    pub fn new(config: AnalysisConfig) -> Self {
        Self { config }
    }

    /// Verify `query` on any custom-labeled/extended [`UniversalModel`] directly
    /// without erasing domain payloads, treating any blocked state as a deadlock.
    pub fn verify_model<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
    ) -> BackendResult {
        self.verify_generic(model, query, |_| true)
    }

    /// Verify `query` on any custom-labeled/extended [`UniversalModel`] using a
    /// caller-supplied deadlock predicate evaluated on blocked markings.
    pub fn verify_with_deadlock<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
        is_deadlock: impl Fn(&crate::net::Marking) -> bool,
    ) -> BackendResult {
        self.verify_generic(model, query, is_deadlock)
    }
}

fn trace_steps<PL, TL, PE, TE, AE>(
    model: &UniversalModel<PL, TL, PE, TE, AE>,
    trace: Vec<TransitionId>,
) -> Vec<BackendTraceStep> {
    trace
        .into_iter()
        .map(|tid| {
            let external_id = model
                .net
                .transition(tid)
                .map_or_else(|| format!("t{}", tid.index()), |t| t.name.clone());
            BackendTraceStep {
                transition: Some(tid),
                external_id,
                delay: None,
            }
        })
        .collect()
}

impl PnBackend for BuiltinLpnBackend {
    fn backend_id(&self) -> &'static str {
        "unipn-builtin-lpn"
    }

    fn supported_profiles(&self) -> UnipnProfile {
        UnipnProfile::LPN | ProfileFlag::ExtendedArcs | ProfileFlag::Priority
    }

    fn verify(&self, model: &UniversalModel, query: &QuerySpec) -> BackendResult {
        self.verify_generic(model, query, |_| true)
    }

    fn verify_labeled<PL: Clone + NodeLabel, TL: Clone + NodeLabel, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
    ) -> BackendResult {
        self.verify_generic(model, query, |_| true)
    }
}

impl BuiltinLpnBackend {
    fn verify_generic<PL: Clone, TL: Clone, PE: Clone, TE: Clone, AE: Clone>(
        &self,
        model: &UniversalModel<PL, TL, PE, TE, AE>,
        query: &QuerySpec,
        is_deadlock: impl Fn(&crate::net::Marking) -> bool,
    ) -> BackendResult {
        let (lpn, step_deg) = model.forget_to_lpn();
        let mut degradations = model.degradations.clone();
        degradations.extend(step_deg);

        let overall = degradations.overall_kind();
        let semantics_preserved =
            matches!(overall, ApproximationKind::Exact | ApproximationKind::Extension);
        let over_approx = overall == ApproximationKind::OverApprox;
        let under_approx = overall == ApproximationKind::UnderApprox;
        let graph = lpn.explore_lpn(&self.config);

        match query {
            QuerySpec::DeadlockFreedom => {
                if !semantics_preserved {
                    return BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unknown,
                        witness: Vec::new(),
                        degradations,
                        summary: "deadlock check is inconclusive under non-exact abstraction"
                            .to_string(),
                    };
                }
                let deadlocks = find_deadlocks(&graph, is_deadlock);
                if let Some(&first_dead) = deadlocks.first() {
                    let witness = trace_steps(&lpn, graph.trace_to(first_dead));
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Violated,
                        witness,
                        degradations,
                        summary: format!("found {} reachable deadlock state(s)", deadlocks.len()),
                    }
                } else if !graph.truncated {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Satisfied,
                        witness: Vec::new(),
                        degradations,
                        summary: format!(
                            "deadlock-free across {} reachable state(s)",
                            graph.state_count()
                        ),
                    }
                } else {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unknown,
                        witness: Vec::new(),
                        degradations,
                        summary: "state-space exploration truncated before proving deadlock freedom"
                            .to_string(),
                    }
                }
            }
            QuerySpec::DeadlockFreedomOutside { allowed_places } => {
                if allowed_places
                    .iter()
                    .any(|p| p.index() >= lpn.net.num_places())
                {
                    return BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unsupported,
                        witness: Vec::new(),
                        degradations,
                        summary: "unknown place id in allowed_places".to_string(),
                    };
                }
                if !semantics_preserved {
                    return BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unknown,
                        witness: Vec::new(),
                        degradations,
                        summary: "deadlock check is inconclusive under non-exact abstraction"
                            .to_string(),
                    };
                }
                let deadlocks = find_deadlocks(&graph, |m| {
                    m.has_tokens_outside(allowed_places) && is_deadlock(m)
                });
                if let Some(&first_dead) = deadlocks.first() {
                    let witness = trace_steps(&lpn, graph.trace_to(first_dead));
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Violated,
                        witness,
                        degradations,
                        summary: format!("found {} reachable deadlock state(s)", deadlocks.len()),
                    }
                } else if !graph.truncated {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Satisfied,
                        witness: Vec::new(),
                        degradations,
                        summary: format!(
                            "deadlock-free outside allowed places across {} reachable state(s)",
                            graph.state_count()
                        ),
                    }
                } else {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unknown,
                        witness: Vec::new(),
                        degradations,
                        summary: "state-space exploration truncated before proving deadlock freedom"
                            .to_string(),
                    }
                }
            }
            QuerySpec::ReachableMarking { required_tokens } => {
                if required_tokens
                    .keys()
                    .any(|place| place.index() >= lpn.net.num_places())
                {
                    return BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unsupported,
                        witness: Vec::new(),
                        degradations,
                        summary: "unknown place id in required_tokens".to_string(),
                    };
                }
                let hit = graph.states.iter().enumerate().find(|(_, state)| {
                    required_tokens
                        .iter()
                        .all(|(&place, &min)| state.tokens(place) >= min)
                });
                if let Some((idx, _)) = hit {
                    if semantics_preserved || under_approx {
                        BackendResult {
                            backend: self.backend_id().to_string(),
                            verdict: BackendVerdict::Satisfied,
                            witness: trace_steps(&lpn, graph.trace_to(idx)),
                            degradations,
                            summary: if semantics_preserved {
                                "target marking is reachable".to_string()
                            } else {
                                "target marking is soundly reachable in under-approximation"
                                    .to_string()
                            },
                        }
                    } else {
                        BackendResult {
                            backend: self.backend_id().to_string(),
                            verdict: BackendVerdict::Unknown,
                            witness: Vec::new(),
                            degradations,
                            summary: "target marking reached only in non-exact abstraction"
                                .to_string(),
                        }
                    }
                } else if !graph.truncated && (semantics_preserved || over_approx) {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Violated,
                        witness: Vec::new(),
                        degradations,
                        summary: if semantics_preserved {
                            "target marking is unreachable".to_string()
                        } else {
                            "target marking is soundly unreachable in over-approximation"
                                .to_string()
                        },
                    }
                } else {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unknown,
                        witness: Vec::new(),
                        degradations,
                        summary: "reachability query inconclusive".to_string(),
                    }
                }
            }
            QuerySpec::PlaceBound { place } => {
                if place.index() >= lpn.net.num_places() {
                    return BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unsupported,
                        witness: Vec::new(),
                        degradations,
                        summary: "unknown place id".to_string(),
                    };
                }
                let max_tok = graph
                    .states
                    .iter()
                    .map(|state| state.tokens(*place))
                    .max()
                    .unwrap_or(0);
                if !graph.truncated && (semantics_preserved || over_approx) {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Satisfied,
                        witness: Vec::new(),
                        degradations,
                        summary: format!(
                            "max_tokens={max_tok}{}",
                            if semantics_preserved {
                                ""
                            } else {
                                " (sound upper bound)"
                            }
                        ),
                    }
                } else {
                    BackendResult {
                        backend: self.backend_id().to_string(),
                        verdict: BackendVerdict::Unknown,
                        witness: Vec::new(),
                        degradations,
                        summary: "place bound query inconclusive".to_string(),
                    }
                }
            }
            QuerySpec::Ctl { .. }
            | QuerySpec::Ltl { .. }
            | QuerySpec::Raw { .. }
            | QuerySpec::BoundedReachability { .. }
            | QuerySpec::SteadyState { .. }
            | QuerySpec::TransientProb { .. }
            | QuerySpec::ParamSynthesis { .. } => BackendResult {
                backend: self.backend_id().to_string(),
                verdict: BackendVerdict::Unsupported,
                witness: Vec::new(),
                degradations,
                summary: "query kind not supported by built-in LPN backend".to_string(),
            },
        }
    }
}
