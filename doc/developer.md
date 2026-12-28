# UniPN Developer Guide

## 1. Defining a Custom `NetSchema`

Use `define_net_schema!` to declare a zero-sized marker struct overriding only the dimensions your formalism needs (unspecified types default to `Token = usize` and `()` everywhere else):

```rust
use unipn::{BoundedCapacity, Interval, NetBuilder, define_net_schema};

define_net_schema! {
    pub struct MyPtpnSchema {
        Capacity = BoundedCapacity,
        Priority = i32,
        Timing = Interval<u64>,
    }
}

let mut b: NetBuilder<MyPtpnSchema> = NetBuilder::new();
let p0 = b.add_place_with("p0", (), BoundedCapacity::unbounded(), (), 1);
let p1 = b.add_place_with("p1", (), BoundedCapacity::reject(1), (), 0);
let t0 = b.add_transition_with("t0", (), 10, Interval::closed(1, 3), (), (), ());
b.add_input(p0, t0, 1);
b.add_output(t0, p1, 1);
let (net, init, ()) = b.into_parts();
```

Built-in schemas:
- `PtSchema` — pure P/T net (`Token = usize`, all other fields `()`).
- `LabeledSchema<PL, TL, Cap = (), PE = (), TE = (), AE = ()>` — arbitrary enum/struct labels and optional capacities/extensions.
- `PriorityTimedSchema<TM = Interval<u64>, PR = i32, Cap = BoundedCapacity, ...>` — Priority Time Petri nets.
- `GuardedSchema<G, U = (), ...>` — custom `GuardPredicate` and `StateUpdater` (wrap `Net<S>` in `StatefulNet<'a, S, E>` when guards/updaters operate on `State<E, usize>`).
- `UniversalSchema<PL = String, TL = String, PE = (), TE = (), AE = ()>` — full interchangeable IR for codecs, degradation tracking, and higher-order / joint timed execution.

## 2. Implementing Capability Traits

Implement only the mathematical traits your custom types need:
- `PlaceCapacity` — expose `capacity() -> Option<usize>` and `capacity_policy() -> CapacityPolicy`.
- `TransitionPriority` — expose an `Ord` static preemption priority (`Priority`).
- `TransitionTiming<Time = u64>` — expose `firing_interval() -> Interval<Time>`.
- `GuardPredicate<Ctx>` (+ `GuardVerdict` for custom truth types such as three-valued verdicts) — evaluate transition guards against `Marking`, `State<E, usize>`, or any custom context.
- `StateUpdater<Ctx>` — apply transition side effects to `Marking` or `State<E, usize>`.
- `VariableAccess<V = String>` — report variable read/write footprints for schema-generic `DataVarIndependence::<V>::from_net`.

`()` implements every trait as a zero-cost no-op default. `FnGuard` and `FnUpdater` wrap closures when named structs are unnecessary.

## 3. Constructing a `UniversalModel`

Use `UniversalBuilder` (or `GenericUniversalBuilder<PL, TL, PE, TE, AE>`) when you need UniPN's codecs, JSON envelope (`unipn-model/3`), degradation ledger, or higher-order DPN/CPN engine. Active `UnipnProfile` flags are inferred automatically on `build_model()`.

```rust
use unipn::{
    CapacityPolicy, ClockPolicy, ColorSort, DataStoreSpec, DataVal, Distribution, Interval,
    TimingSpec, UniversalBuilder,
};

let mut b = UniversalBuilder::new();
let start = b.add_colored_place("start", "Start", 1, ColorSort::Int { domain: Some((0, 4)) });
let buf = b.add_bounded_place("buf", "Buffer", 0, 2, CapacityPolicy::Reject);
let t = b.add_timed_transition(
    "send",
    "send",
    TimingSpec::interval(Interval::closed(1, 3))
        .with_policy(ClockPolicy::EnablingMemory)
        .with_distribution(Distribution::Deterministic { delay: 2.0 }),
);
b.add_input(start, t, 1);
b.add_output(t, buf, 1);

let mut store = DataStoreSpec::new();
store.init_vars.insert("x".to_string(), DataVal::int(0));
let model = b.build_model().with_data_store(store);
```

To export or analyze a custom `Net<S>` through `UniversalModel` and external codecs, implement `LiftToUniversal<S>` and call `UniversalModel::lift_with(&net, &initial, &lifter)` (preserving guards, updates, arc inscriptions, metadata, data stores, and parameters), or use `UniversalModel::lift_from(...)` for simple label/capacity/priority/timing projections.

## 4. Explicit Projections and Soundness Checks

Always inspect the returned `DegradationReport` before treating a solver answer as exact:

- `model.instantiate(&valuation)` — substitutes `ParamSpec` parameters across markings, capacities, arc weights, guards, updates, and `ParamInterval`s, clearing `ProfileFlag::Parametric` after validation.
- `model.forget_parametric()` — drops uninstantiated symbolic parameters and records `Incomplete`.
- `model.forget_stochastic()` — drops distributions while keeping support intervals.
- `model.forget_timing()` — drops transition intervals and arc age intervals.
- `model.forget_priorities()` — zeroes static and `Immediate` priorities.
- `model.forget_data()` / `model.forget_color()` — relax data or color axes independently.
- `model.forget_to_lpn()` — projects to the discrete LPN subset.
- `model.to_timed_skeleton()` — projects to a clean dense-time model for `analysis::tpn::state_class_graph`.

## 5. Running Analysis Engines

- **Discrete & priority exploration**: `explore(&net, initial, &config)`, `explore(&net.with_priority(), initial, &config)`, or `model.explore_lpn(&config)`.
- **Extra-state guarded nets**: wrap `net` with `StatefulNet::new(&net)` and pass `State::new(initial_marking, initial_extra)` to `explore`.
- **Higher-order execution (DPN & numeric-token CPN)**: `model.explore_higher_order(&config, HigherOrderConfig::default())` or `BuiltinHigherOrderBackend::default().verify_with_deadlock(&model, &query, is_deadlock)`.
- **Custom deadlock predicates**: because UniPN has no hardcoded terminal-place role, `QuerySpec::DeadlockFreedom` treats any blocked state as a deadlock by default. Use `QuerySpec::DeadlockFreedomOutside { allowed_places }` through any `&dyn PnBackend` to exempt valid halting/resource places, or call `verify_with_deadlock` for arbitrary predicates.
- **Generic POR**: compose `StructuralArcIndependence::from_net(&net)`, `PriorityIndependence::from_net(&net)`, and `DataVarIndependence::<V>::from_net(&net, visible)` / `DataVarIndependence::from_model(&model, visible)` via `UnionIndependence` inside `PorExplorer`.
- **Structural invariants & LP pruning**: `analysis::invariants::p_semiflows(&net, FarkasLimits::default())`, `model.p_invariant_status(&flow)`, `NetStructuralProver` (`NetPInvariantProver`), and `check_net_state_equation_reachability(&net, &initial, &target_ge, &solver)`.
- **Label-level analyses**: `partition_places(&net, canonical)`, `partition_transitions`, `PlaceLabeling`, `states_where`, and `unfired_labels_in`.
- **Reduction**: implement `NetReducer<S>` (`IdentityReducer`) or compose `NetReductionRule<S>` (`DuplicateSilentNetTransitionRule`) inside `NetReductionPipeline<S>` via `net.reduce_with` / `model.reduce_with`, or use `ModelReducer` / `ReductionRule` (`ReductionPipeline`, `DuplicateSilentTransitionRule`) via `model.reduce_model_with`.
- **CTL / fair-LTL**: `check_ctl`, `check_ltl`, `CtlChecker`, `LtlChecker`, and `PastLtlChecker` (`BuiltinPastLtlChecker`).
- **Stuttering refinement**: `check_stuttering_refinement(...)` or `check_net_refinement(...)` (check `res.tau_divergences` for silent divergence cycles).
- **Generic obligations**: define your own obligation ID `K`, atom `A`, and optional `FairnessAttribution` oracle, then call `check_obligations` / `check_obligations_graph`.
- **Dense-time DBM SCG** (`timed` feature): call `unipn::analysis::tpn::state_class_graph(&net, initial, TpnSemantics::default(), &config)` directly on any `Net<S>` where `S::Timing: TransitionTiming<u64>`, or `model.explore_timed_higher_order(...)` for joint `Time + Data/Color` state-class graphs.

## 6. Implementing Custom `ExternalCodec` and `PnBackend` Adapters

1. **`ExternalCodec`**:
   - Return a stable lowercase `format_id()` and `native_profiles()`.
   - On `import(&str)`, reject empty/duplicate external IDs (unless the format explicitly separates place and transition namespaces) and weight-`0` non-reset arcs with `CodecError::ParseError`, returning `(UniversalModel, IdMap, DegradationReport)`.
   - On `export(&UniversalModel)`, validate timing intervals/distributions (returning `CodecError::InvalidModel` on invalid specs) and record all unsupported features via `DegradationReport`.
2. **`PnBackend`**:
   - Declare `backend_id()` and `supported_profiles()`.
   - Never return `Satisfied` on non-exact abstractions where soundness requires exactness or over-/under-approximation parity.
   - Populate `BackendTraceStep::external_id` so callers can call `result.resolve_witness_ids(&id_map)`.

## 7. Repository Layout

```text
src/
  lib.rs          # Crate docs and re-exports
  net/            # Layer 0 NetSchema, capabilities, time, firing, labels, builder
  universal/      # UniversalSchema, profile lattice, expr/interval, codecs, backends
    formats/      # Zero-dep XML parser + PNML, Tina, LoLA, Romeo, TAPAAL, ORIS, JSON
  analysis/       # POR, invariants, structural, labels, obligations, refinement, temporal, tpn
examples/         # Custom schemas plus runnable examples for every profile and codec
tests/            # Schema-generic, property, codec, and analysis integration tests
doc/
  architecture.md # Design and soundness model
  developer.md    # Contributor and integrator guide
```

## 8. Feature Flags, Testing, Fuzzing, and Verification

- `default = ["timed"]`: enables `analysis::tpn` DBM state-class reachability.
- `json`: enables `universal::formats::JsonCodec` (`unipn-model/3`) backed by optional `serde_json`.
- `--no-default-features`: compiles discrete-only core, codecs, and analyses with `serde` as the sole runtime dependency.
- Pure-English policy: all source files, comments, rustdocs, docs, tests, examples, commits, and PR bodies must stay in English (no CJK characters).
- Zero extra default runtime dependencies: keep default `[dependencies]` strictly limited to `serde` (`serde_json` is optional behind `json`).

Run before opening a PR:

```bash
cargo test
cargo test --no-default-features
cargo test --all-features
cargo test --examples --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --all-targets --no-default-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
```

Coverage-guided `cargo-fuzz` targets (`fuzz_xml`, `fuzz_codecs`, `fuzz_universal_engines`, `fuzz_schema_generics`) live under `fuzz/` for Linux/nightly runs or SSH offloading via `fuzz/run_remote.ps1` / `fuzz/run_remote.sh` (`UNIPN_FUZZ_REMOTE=user@linux-host`).
