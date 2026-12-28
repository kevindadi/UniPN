# UniPN Architecture

UniPN is designed as a **pure intermediate-layer Petri-net library** rather than a collection of tool-specific net implementations. Downstream systems (compilers, requirement verifiers, MIR extractors, external tool bridges) own their domain semantics and lower into UniPN's single profile-tagged model.

## Why No Specific Frontends?

Maintaining separate P/T, CVN, HLN, PTPN, TPN, and labeled net types duplicates graph construction, firing rules, analysis adapters, and conversion matrices. Collapsing them into one core (`Net<UniversalPlace, UniversalTransition, UniversalArc>`) plus orthogonal profile bits achieves:

- **Zero duplicated graph or logic engines**: invariants, POR, CTL/fair-LTL, stuttering refinement, and DBM state-class exploration operate on one structure.
- **Explicit interoperability**: every external tool format maps onto a subset of `UnipnProfile`, and every unsupported feature is recorded in `DegradationReport`.
- **Minimal footprint**: `serde` is the only runtime dependency.

## Four-Layer Architecture

```mermaid
flowchart TD
    L0["Layer 0: net (Generic Structural Core)<br/>Net, Place, Transition, Arc (6 ArcDir), Marking&lt;T&gt;, TokenBag&lt;V&gt;, PlaceTokens, State&lt;E,T&gt;, IncidenceMatrix"]
    L1["Layer 1: universal (Higher-Order & Symbolic IR)<br/>UniversalModel, UnipnProfile (10 flags), TokenInit, Expr (Lit/Ref/Param), ParamInterval, InputArcTerm/TokenOutputTerm, ParamSpec"]
    L2["Layer 2: Projections, Codecs & Backends<br/>instantiate / forget_parametric / forget_* / to_timed_skeleton + DegradationReport<br/>ExternalCodec (PNML, Tina, LoLA, Romeo, TAPAAL, ORIS, JsonCodec v2) + PnBackend + IdMap"]
    L3["Layer 3: analysis & Execution Engines<br/>TransitionSystem / explore_ts, HigherOrderNetView, por, invariants, temporal (CTL/LTL), refinement, obligations, tpn (DBM SCG)"]

    L0 --> L1
    L1 --> L2
    L1 --> L3
    L2 --> L3
```

### Layer 0 — `src/net/`

Fixed graph skeleton and algebraic substrate:
- `Place<PK>`, `Transition<TK>`, `Arc<AK>` with contiguous `PlaceId` / `TransitionId`.
- **Six `ArcDir` variants**: `Input`, `Output`, `Read`, `Inhibitor`, `Reset`, and `Broadcast { to }`.
- **Generic token algebra**: `PlaceTokens`, canonical `TokenBag<V: Ord>` (serialized as sorted `(V, usize)` pairs), `Marking<T = usize>`, `State<E = (), T = usize>`, derived `Incidence` / `IncidenceMatrix`, structural firing primitives (`firing.rs`), and role/label traits (`roles.rs`, `labels.rs`).

### Layer 1 — `src/universal/` (Profile Product Lattice)

```mermaid
flowchart LR
    PT["Pt"]
    EXT["ExtendedArcs"]
    LAB["Labeled"]
    PRIO["Priority"]
    TIME["Time / ArcTime"]
    STOCH["Stochastic"]
    COLOR["Color"]
    DATA["Data"]
    MODEL["UniversalModel"]

    PT --> MODEL
    EXT --> MODEL
    LAB --> MODEL
    PRIO --> MODEL
    TIME --> MODEL
    STOCH --> MODEL
    COLOR --> MODEL
    DATA --> MODEL
```

- **Discrete LPN subset**: `Pt`, `ExtendedArcs`, `Labeled`, `Priority` (`CapacityPolicy::{Reject, Clamp}`, `PriorityView`). `UniversalPlace<PL = String>`, `UniversalTransition<TL = String>`, `UniversalNet<PL, TL>`, and `UniversalModel<PL, TL>` parameterize node labels via [`NodeLabel`] so downstream tools can embed strongly-typed domain metadata directly in the net while erasing to `UniversalModel<String, String>` (`erase_labels()`) for external codecs.
- **Timed & Stochastic subset (GTSPN)**: `Interval` / `UpperBound`, `ClockPolicy::{EnablingMemory, AgeMemory, Resampling}`, `TimingSpec`, `ArcTiming`, and `Distribution` (every valid distribution induces a canonical `support_enclosure() -> (Interval, ApproximationKind)`).
- **Color, Data & Parametric subset (CPN / HLPN / Parametric)**: `ColorSort`, `DataVal` (incl. `Unit`), `TokenInit::{Count, Bag, Symbolic}`, `Expr` (incl. `Param`), `BoolExpr`, `VarUpdate`, `InputArcTerm` / `TokenOutputTerm`, `ParamSpec`, `ParamInterval`, `ArcDataSpec`, `TransitionDataSpec`, and `DataStoreSpec`.
- **Zero split state**: ordinary token counts, typed/numeric token bags, and symbolic initial counts all live inside `UniversalModel::initial: Marking<TokenInit>`.

### Layer 2 — Forgetful Functors, Soundness Matrix, Codecs, and Backends

Cross-profile conversions never drop semantics silently. Every projection appends entries to `DegradationReport`, folded using the `ApproximationKind` lattice (`Exact < Extension < {OverApprox, UnderApprox} < Incomplete`).

| Projection / Export | Approximation | Safety (Deadlock / Bounds) | Liveness / Refinement |
| :--- | :--- | :--- | :--- |
| Matching profile round-trip | `Exact` | Sound | Sound |
| Metadata-only annotation | `Extension` | Sound | Sound |
| `forget_stochastic` (keep `support`) | `OverApprox` | Sound | `Unknown` |
| `forget_timing` / `forget_priorities` | `OverApprox` | Sound | `Unknown` |
| `forget_data` / `forget_color` | `OverApprox` | Sound | `Unknown` |
| `forget_parametric` / invalid distribution / unsupported arc | `Incomplete` | `Unknown` | `Unknown` |

External tool interoperability lives behind two traits and versioned envelopes:
- **`ExternalCodec`**: zero-dependency bidirectional codecs (`PnmlCodec`, `TinaCodec`, `LolaCodec`, `RomeoCodec`, `TapaalCodec`, `OrisCodec`) plus optional lossless **`JsonCodec`** (`unipn-model/2`, feature `json`) returning `(model_or_text, IdMap, DegradationReport)`.
- **Validation & report envelopes**: `UniversalModel::validate()` / `validate_all()` enforce ID alignment, marking length, arc endpoints/weights, timing specs, parametric intervals, color sorts, data domains, and parameter specs. `UnipnReportEnvelope<T>` (`unipn-report/1`) wraps serializable analysis payloads while keeping domain-specific formats (such as SARIF 2.1.0) in downstream callers.
- **`PnBackend`**: uniform verification contract (`BuiltinLpnBackend` and `BuiltinHigherOrderBackend` included) returning `BackendVerdict`, `BackendTraceStep` witness steps, and `DegradationReport`. Callers resolve witness IDs through `IdMap` back to their own source spans.

### Layer 3 — `src/analysis/` & `src/universal/exec_hlpn.rs` (Net-Agnostic Engines & Pluggable Traits)

- **Multi-formalism generic contracts**:
  - `CountMarkingView` / `CountMarkingMut` / `TokenStore<T>` / `TokenAlgebra` decouple deadlock checks (`is_deadlock_view`) and semiflow evaluation (`weighted_sum_view`, `weighted_sum_symbolic`) from concrete `Vec<usize>` markings across P/T, DPN, CPN, TPN, and Parametric nets.
  - `StepObserver<E>` & `ObservableTransitionSystem` emit zero-overhead typed step diagnostics (`CapacityClampEvent`, `StepDiagnostic`) across `UniversalNet`, `HigherOrderNetView`, `StateClassSpace`, and `TimedHigherOrderSpace`.
  - `UniversalModel::recommended_execution_mode()` and `explore_lpn_with` / `explore_higher_order_with` / `state_class_graph_with` / `timed_higher_order_graph_with` unify pluggable `StateExplorer` dispatch across discrete, higher-order, and dense-time formalisms.
  - `ExternalCodec::export_labeled`, `JsonCodec::{export_typed, import_typed}`, and `PnBackend::verify_labeled` thread generic `<PL: NodeLabel, TL: NodeLabel>` end-to-end (with extended `QuerySpec` variants for timed, stochastic, and parametric solvers).
  - `StateGraph` / `BidirStateGraph` (including `truncated_states()`, `compute_sccs_in`, `StopCondition`, `BoundAction`, `WeightedAction`, `TimedAction`).
  - `IndependenceRelation<S, A>` (`StructuralArcIndependence`, `DataVarIndependence`, `PriorityIndependence`, `UnionIndependence`), `AmpleSelector`, and `PorExplorer` (`Safety` / `Liveness` / `Branching` C4).
  - `NetReducer` / `ModelReducer` / `ReductionRule` (`ReductionPipeline`, `DuplicateSilentTransitionRule`) with explicit profile soundness gating.
  - `AtomEvaluator` (batch `eval_state_set`), `ActionAtomEvaluator` (full `&G::Action`), `FairnessExpr` compound fairness, `CtlChecker`, `LtlChecker` (`check_ltl_steps`), and `PastLtlChecker` (`BuiltinPastLtlChecker`).
  - `LinearSolver` (`check_state_equation_reachability`) and profile-aware `StructuralProver` (`PInvariantProver`).

- **`TransitionSystem` / `explore_ts` / `explore` / `por`**: action-generic BFS/DFS reachability (supporting plain `TransitionId` and binding-carrying `FiredMode`) and Ample-set partial-order reduction (`C0`–`C3`).
- **`HigherOrderNetView` / `BuiltinHigherOrderBackend`**: executes P/T, DPN, and bounded numeric/colored-token CPN models natively with backtracking binding enumeration, `Broadcast` bag transfer, domain overflow policies, and exact `DegradationReport` tracking.
- **`invariants`**: exact `i128` Farkas elimination for minimal-support P-/T-semiflows and generic `Marking<T>` status checks.
- **`temporal`**: CTL fixpoint checking, GBA-based fair-LTL checking, non-vacuity checks, and counterexample explanations.
- **`refinement`**: stuttering simulation checking with deadlock and lock-divergence guards.
- **`obligations`**: abstract `ObligationStateView` contract decoupling temporal bug checks (`BugKind`) from any specific state representation.
- **`tpn`** (feature `timed`): shared canonical DBM `FiringDomain<K>` backing both classical Merlin-Farber `StateClass` (`to_timed_skeleton`) and generic `TimedStateClass<S, K>` / `TimedHigherOrderSpace` (`HigherOrderStateClass` with binding-level `FiredMode` clocks for joint `Time + Data/Color` exploration, also invoked natively by `BuiltinHigherOrderBackend`).
