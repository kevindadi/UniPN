# UniPN Architecture

UniPN (`v0.5.0`) is a **pure schema-generic intermediate-layer Petri-net library** rather than a collection of tool-specific net implementations or hardcoded domain enums. Downstream systems (priority time Petri-net verifiers, labeled concurrency bug detectors, compilers, external tool bridges) define their own place/transition classifications, timing representations, priorities, guards, and updaters via `NetSchema`, and run UniPN's shared structural, algebraic, temporal, and timed analysis engines directly on their own schema.

## Why `NetSchema` Associated Types Instead of Feature-Gated Fields or Domain Enums?

1. **Zero-cost optional dimensions**: Every node/arc attribute is an associated type on `NetSchema` defaulting to `()`. Under monomorphization, `Place<PtSchema>` and `Transition<PtSchema>` carry zero extra bytes for unused attributes, and multiple distinct schemas coexist cleanly in the same binary without feature unification conflicts.
2. **True extensibility**: There are no closed enums like `ControlSub` or `PlaceClass`, and no hardcoded domain traits like `TransitionRole` or `BugKind`. Callers bring arbitrary multi-variant enums, structs, priority orders, timing specs, guard predicates, and state updaters.
3. **Minimal footprint**: `serde` is the only default runtime dependency.

## Four-Layer Architecture

```mermaid
flowchart TD
    L0["Layer 0: net (Schema-Generic Structural Core)<br/>NetSchema, define_net_schema!, Net&lt;S&gt;, Place&lt;S&gt;, Transition&lt;S&gt;, Arc&lt;S&gt;, Interval&lt;T&gt;<br/>PlaceCapacity, TransitionPriority, TransitionTiming, GuardPredicate, StateUpdater<br/>StatefulNet, PriorityView, Marking&lt;T&gt;, TokenBag&lt;V&gt;, IncidenceMatrix"]
    L1["Layer 1: universal (Interchangeable IR Schema)<br/>UniversalSchema&lt;PL,TL,PE,TE,AE&gt;, UniversalModel, UnipnProfile, TokenInit<br/>Expr, BoolExpr, VarUpdate, ParamInterval, InputArcTerm/TokenOutputTerm, ParamSpec"]
    L2["Layer 2: Projections, Codecs &amp; Backends<br/>lift_from / instantiate / forget_* / to_timed_skeleton + DegradationReport<br/>ExternalCodec (PNML, Tina, LoLA, Romeo, TAPAAL, ORIS, JsonCodec v3) + PnBackend + IdMap"]
    L3["Layer 3: analysis &amp; Execution Engines<br/>TransitionSystem / explore_ts, HigherOrderNetView, por, invariants, structural<br/>labels, temporal (CTL/LTL), refinement, obligations (ObligationSpec), tpn (DBM SCG)"]

    L0 --> L1
    L1 --> L2
    L1 --> L3
    L0 --> L3
    L2 --> L3
```

### Layer 0 — `src/net/`

Schema-generic graph core and mathematical capability layer:
- **`schema.rs`**: `NetSchema` (13 associated types: `Token`, `PlaceLabel`, `Capacity`, `PlaceExt`, `TransitionLabel`, `Priority`, `Timing`, `Guard`, `Update`, `TransitionExt`, `ArcTiming`, `ArcInscription`, `ArcExt`), built-in markers (`PtSchema`, `LabeledSchema`, `PriorityTimedSchema`, `GuardedSchema`), and `define_net_schema!`.
- **Manual derives & serde bounds**: `Place<S>`, `Transition<S>`, `Arc<S>`, `Net<S>`, and `NetBuilder<S, E>` place bounds strictly on associated types, so schema marker structs need zero derives and non-`Default` labels deserialize cleanly.
- **`time.rs`**: generic `UpperBound<T = u64>`, `Interval<T = u64>`, and `IntervalError` working over any `Ord` type.
- **`capabilities.rs`**: `CapacityPolicy::{Reject, Clamp}`, `BoundedCapacity`, `PlaceCapacity`, `TransitionPriority`, `TransitionTiming<Time>`, `GuardVerdict`, `GuardPredicate<Ctx>` (+ `FnGuard`), `StateUpdater<Ctx>` (+ `FnUpdater`), and `VariableAccess<V = String>`, with ZST `()` no-op defaults.
- **Six `ArcDir` variants**: `Input`, `Output`, `Read`, `Inhibitor`, `Reset`, and `Broadcast { to }`.
- **`firing.rs`**: shared two-phase atomic firing (`fire_discrete_observed`), blanket `Semantics<State = Marking>` / `ObservableTransitionSystem<Event = CapacityClampEvent>` for `Net<S: NetSchema<Token = usize>>`, `StatefulNet<'a, S, E>` for extra-state guards/updaters, and `PriorityView<'a, S>` for static priority preemption over any `Net<S>`.
- **`labels.rs`**: `Labeled` and `NodeLabel` traits for canonical node labeling without imposing domain semantics.

### Layer 1 — `src/universal/` (Profile Product Lattice)

`UniversalSchema<PL, TL, PE, TE, AE>` is one built-in instantiation of `NetSchema` used by UniPN's external codecs, JSON envelope (`unipn-model/3`), degradation ledger, and higher-order / joint timed execution engines:

- **Discrete LPN subset**: `Pt`, `ExtendedArcs`, `Labeled`, `Priority` (`BoundedCapacity`, `i32` priority). Custom `<PL, TL, PE, TE, AE>` payloads pass through directly and erase to `<String, String>` via `erase_labels()` or transform via `map_labels()` / `into_mapped_labels()`.
- **Timed & Stochastic subset (GTSPN)**: `Interval<u64>`, `ClockPolicy::{EnablingMemory, AgeMemory, Resampling}`, `TimingSpec`, `ArcTiming`, and `Distribution` (every valid distribution induces a canonical `support_enclosure() -> (Interval, ApproximationKind)`).
- **Color, Data & Parametric subset**: `ColorSort`, `DataVal`, `TokenInit::{Count, Bag, Symbolic}`, `Expr`, `BoolExpr`, `VarUpdate`, `InputArcTerm` / `TokenOutputTerm`, `ParamSpec`, `ParamInterval`, `ArcDataSpec`, `TransitionDataSpec`, and `DataStoreSpec`.
- **`UniversalModel::lift_with<S, L>(&net, &initial, &lifter)`** / `LiftToUniversal<S>` (and legacy `lift_from<S>`): lifts any custom `Net<S>` into `UniversalModel` while optionally preserving guards, updates, arc inscriptions, metadata extensions, data stores, and parameters.

### Layer 2 — Forgetful Functors, Soundness Matrix, Codecs, and Backends

Every lossy projection appends entries to `DegradationReport`, folded using the `ApproximationKind` lattice (`Exact < Extension < {OverApprox, UnderApprox} < Incomplete`).

| Projection / Export | Approximation | Safety (Deadlock / Bounds) | Liveness / Refinement |
| :--- | :--- | :--- | :--- |
| Matching profile round-trip | `Exact` | Sound | Sound |
| Metadata-only annotation | `Extension` | Sound | Sound |
| `forget_stochastic` (keep `support`) | `OverApprox` | Sound | `Unknown` |
| `forget_timing` / `forget_priorities` | `OverApprox` | Sound | `Unknown` |
| `forget_data` / `forget_color` | `OverApprox` | Sound | `Unknown` |
| `forget_parametric` / invalid distribution / unsupported arc | `Incomplete` | `Unknown` | `Unknown` |

External tool interoperability lives behind `ExternalCodec` (`PnmlCodec`, `TinaCodec`, `LolaCodec`, `RomeoCodec`, `TapaalCodec`, `OrisCodec`, plus optional lossless `JsonCodec` at `unipn-model/3`) and `PnBackend` (`BuiltinLpnBackend`, `BuiltinHigherOrderBackend`). Because UniPN carries no hardcoded terminal-place role, `QuerySpec::DeadlockFreedom` treats any blocked state as a deadlock; `QuerySpec::DeadlockFreedomOutside { allowed_places }` provides a serializable, backend-neutral way to declare valid halting/resource places across any `&dyn PnBackend`, and `verify_with_deadlock` accepts arbitrary predicates.

### Layer 3 — `src/analysis/` & `src/universal/exec_hlpn.rs`

Analysis engines consume `Net<S>` and capability traits directly—most never require `UniversalModel`:
- **`graph.rs`**: `TransitionSystem`, `ActionTransition`, `ObservableTransitionSystem`, `StateGraph`, `BidirStateGraph`, `explore_ts`, `explore_ts_with_stop`, `compute_sccs_in`, and `find_deadlocks_in`.
- **`por.rs`**: `IndependenceRelation`, `StructuralArcIndependence::from_net<S>`, `PriorityIndependence::from_net<S>`, `DataVarIndependence::<V>::from_net<S>` (via `VariableAccess<V>`) / `DataVarIndependence::from_model`, `UnionIndependence`, `IndependenceAmpleSelector`, and `PorExplorer` (`Safety` / `Liveness` / `Branching` C4).
- **`invariants.rs` & `structural.rs`**: exact `i128` Farkas P-/T-semiflows, `check_net_state_equation_reachability<S, Sol>`, `check_state_equation_reachability`, `NetStructuralProver<S>` (`NetPInvariantProver`), and `StructuralProver` (`PInvariantProver`).
- **`labels.rs`**: closure-based `partition_places`, `partition_transitions`, `unfired_labels`, `unfired_labels_in`, `PlaceLabeling`, and `states_where` over any `Net<S>`.
- **`reduce.rs`**: `NetReducer<S>` (`IdentityReducer`, `NetReductionPipeline<S>` + `NetReductionRule<S>` + `DuplicateSilentNetTransitionRule`, `Net::reduce_with`), `ModelReducer`, `ReductionRule`, `ReductionPipeline`, and `DuplicateSilentTransitionRule`.
- **`temporal/`**: CTL fixpoint checking, GBA-based fair-LTL checking, compound `FairnessExpr`, `PastLtlChecker`, non-vacuity checks, and counterexample explanations.
- **`refinement.rs`**: stuttering simulation checking with deadlock and `tau_divergences` guards.
- **`obligations.rs`**: domain-agnostic `ObligationSpec<K, A>`, `FairnessAttribution` (+ `NoFairnessAttribution`), `ObligationReport<K>`, `check_obligations_graph`, and `check_obligations`.
- **`tpn/`** (feature `timed`): shared canonical DBM `FiringDomain<K>` backing `StateClassSpace<'a, S>` / `state_class_graph<S>` for any `Net<S>` where `S::Timing: TransitionTiming<u64>`, plus `TimedHigherOrderSpace` for joint `Time + Data/Color` exploration over `UniversalModel`.
