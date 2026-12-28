# UniPN Developer Guide

## 1. Constructing a `UniversalModel`

Use `UniversalBuilder` to build nets across any combination of `UnipnProfile` flags. Active flags are inferred automatically on `build_model()`.

```rust
use unipn::{
    CapacityPolicy, ClockPolicy, ColorSort, ControlSub, DataStoreSpec, DataVal, Distribution,
    Interval, PlaceRoleTag, TimingSpec, UniversalBuilder, UniversalPlace,
};

let mut b = UniversalBuilder::new();
let start = b.add_marked_place(
    "start",
    UniversalPlace::labeled("Start")
        .with_role(PlaceRoleTag::Control(ControlSub::FunctionStart))
        .with_color_sort(ColorSort::Int { domain: Some((0, 4)) }),
    1,
);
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

## 2. Explicit Projections and Soundness Checks

Always inspect the returned `DegradationReport` before treating a solver answer as exact:

- `model.instantiate(&valuation)` — substitutes `ParamSpec` parameters across markings, capacities, arc weights, guards, updates, and `ParamInterval`s, clearing `ProfileFlag::Parametric` after validation.
- `model.forget_parametric()` — drops uninstantiated symbolic parameters and records `Incomplete`.
- `model.forget_stochastic()` — drops distributions while keeping support intervals.
- `model.forget_timing()` — drops transition intervals and arc age intervals.
- `model.forget_priorities()` — zeroes static and `Immediate` priorities.
- `model.forget_data()` / `model.forget_color()` — relax data or color axes independently.
- `model.forget_to_lpn()` — projects to the discrete LPN subset.
- `model.to_timed_skeleton()` — projects to a clean dense-time model for `analysis::tpn::state_class_graph`.

## 3. Running Analysis Engines

- **Discrete exploration**: `model.explore_lpn(&AnalysisConfig::default())` or `explore(&model.net.with_priority(), model.initial_count_marking().unwrap(), &config)`.
- **Higher-order execution (DPN & numeric-token CPN)**: `model.explore_higher_order(&AnalysisConfig::default(), HigherOrderConfig::default())` or `BuiltinHigherOrderBackend::default().verify(&model, &query)`.
- **Action-generic systems & custom state graphs**: implement `TransitionSystem` (and `ActionTransition` for transition-linked actions) and call `explore_ts(&sys, initial, &config)` or plug in a custom `StateExplorer` returning any `StateGraph` / `BidirStateGraph` (usable with `find_deadlocks_in`, `unfired_transitions_in`, `unfired_labels_in`, `CtlChecker`, and `LtlChecker`).
- **Generic domain labels**: implement `NodeLabel` on custom place/transition metadata types, build `UniversalModel<PL, TL>` via `GenericUniversalBuilder<PL, TL>`, run `BuiltinLpnBackend::verify_model` / `BuiltinHigherOrderBackend::verify_model` directly, and call `model.erase_labels()` before invoking string-based `ExternalCodec`s.
- **Pluggable structural reduction**: implement `NetReducer<PK, TK, AK, T>` (built-in baseline: `IdentityReducer`) via `model.reduce_with(&reducer, &preserved)`, or profile-aware `ModelReducer` / `ReductionRule` (built-in `ReductionPipeline` + `DuplicateSilentTransitionRule`) via `model.reduce_model_with(&pipeline, &preserved)`.
- **Marking views, step observers & generic dispatch**: implement `CountMarkingView` / `CountMarkingMut` / `TokenAlgebra` for custom markings (e.g. bit-packed), `StepObserver<E>` for `ObservableTransitionSystem::fire_observed`, and dispatch via `recommended_execution_mode()` + `explore_lpn_with` / `explore_higher_order_with` / `state_class_graph_with` / `timed_higher_order_graph_with`.
- **Generic POR, SCCs & early stop**: compose `StructuralArcIndependence`, `DataVarIndependence`, `PriorityIndependence` via `UnionIndependence` inside `PorExplorer` (`Safety`/`Liveness`/`Branching`); compute SCC/BSCC condensation with `compute_sccs_in(&graph)` and pass `StopCondition` to `explore_ts_with_stop`.
- **Pluggable temporal checking**: implement `AtomEvaluator<A>` (with optional batch `eval_state_set`), `ActionAtomEvaluator<Act, A>`, `CtlChecker<G>`, `LtlChecker<G>` (with compound `FairnessExpr` and `check_ltl_steps`), and `PastLtlChecker<G>` (`BuiltinPastLtlChecker`).
- **Injectable LP & structural provers**: implement `LinearSolver` for `check_state_equation_reachability` and profile-aware `StructuralProver` (built-in: `PInvariantProver`).
- **Generic codecs & backends**: `ExternalCodec::export_labeled`, `JsonCodec::{export_typed, import_typed}`, and `PnBackend::verify_labeled` support custom `<PL: NodeLabel, TL: NodeLabel>` directly.
- **Structural invariants**: `analysis::invariants::p_semiflows(&model.net, FarkasLimits::default())` and `p_invariant_status(&model.net, &flow, &model.initial)`.
- **CTL / fair-LTL**: `check_ctl(&graph, &formula, eval_atom, fmt_atom)` and `check_ltl(&graph, &formula, &fairness, eval_atom, fmt_atom)`.
- **Stuttering refinement**: `check_stuttering_refinement(...)` or `check_net_refinement(...)`.
- **Generic obligations**: implement `ObligationStateView` for your explored graph and call `check_obligations_graph(...)`.
- **Dense-time DBM SCG** (`timed` feature):
  ```rust
  let (timed, deg) = model.to_timed_skeleton();
  let scg = unipn::analysis::tpn::state_class_graph(
      &timed.net,
      timed.initial_count_marking().unwrap(),
      unipn::analysis::tpn::TpnSemantics::default(),
      &unipn::AnalysisConfig::default(),
  )?;
  ```
- **Joint dense-time + higher-order SCG** (`timed` feature, `Time + Data/Color` with binding-level `FiredMode` clocks):
  ```rust
  let joint = model.explore_timed_higher_order(
      &unipn::AnalysisConfig::default(),
      unipn::HigherOrderConfig::default(),
      unipn::analysis::tpn::NewlyEnabled::Atomic,
  )?;
  ```
  `BuiltinHigherOrderBackend::verify` dispatches to `explore_timed_higher_order` automatically when `timed` is enabled and the model carries timing constraints, keeping `Data`, `Color`, `Broadcast`, and bounded capacities intact while recording any unsupported `ArcTime`/`ClockPolicy`/`core`/`urgent`/`Priority`/`Stochastic` losses explicitly.

## 4. Implementing Custom `ExternalCodec` and `PnBackend` Adapters

1. **`ExternalCodec`**:
   - Return a stable lowercase `format_id()`.
   - Declare `native_profiles()`.
   - On `import(&str)`, reject empty/duplicate external IDs (unless the format explicitly separates place and transition namespaces) and weight-`0` non-reset arcs with `CodecError::ParseError`, returning `(UniversalModel, IdMap, DegradationReport)`.
   - On `export(&UniversalModel)`, validate timing intervals/distributions (returning `CodecError::InvalidModel` on invalid specs) and record all unsupported features via `DegradationReport`.
2. **`PnBackend`**:
   - Declare `backend_id()` and `supported_profiles()`.
   - In `verify(&UniversalModel, &QuerySpec)`, never return `Satisfied` on non-exact abstractions where soundness requires exactness or over-/under-approximation parity.
   - Populate `BackendTraceStep::external_id` so callers can call `result.resolve_witness_ids(&id_map)`.

## 5. Repository Layout

```text
src/
  lib.rs          # Crate docs and re-exports
  net/            # Layer 0 generic graph, arcs, incidence, firing, roles, labels
  universal/      # Profile lattice, expr/interval, forgetful functors, codecs, backends
    formats/      # Zero-dep XML parser + PNML, Tina, LoLA, Romeo, TAPAAL, ORIS
  analysis/       # POR, invariants, labels, obligations, refinement, temporal, tpn
examples/         # Runnable examples for every UniPN profile and codec
tests/            # Net-agnostic integration tests
doc/
  architecture.md # Design and soundness model
  developer.md    # Contributor and integrator guide
```

## 6. Feature Flags, Testing, Fuzzing, and Verification

- `default = ["timed"]`: enables `analysis::tpn` DBM state-class reachability.
- `json`: enables `universal::formats::JsonCodec` (`unipn-model/2`) backed by optional `serde_json`.
- `--no-default-features`: compiles discrete-only core, codecs, and analyses with `serde` as the sole runtime dependency.
- `UniversalModel::validate()` / `validate_all()`: validates ID alignment, marking length, arc endpoints/weights, timing specs, color sorts, and data domains.
- Property & differential testing (`proptest` dev-dependency only):
  - `tests/prop_algorithms.rs`: POR vs full exploration, Farkas P-/T-semiflow algebra and behavioral invariance, stuttering refinement reflexivity/stutter-invariance/transitivity/witness replay, Kleene three-valued guard monotonicity, DBM normalization idempotence, and untimed SCG equivalence.
  - `tests/prop_codecs_and_degradation.rs`: arbitrary-input codec panic-freedom + `validate()` postcondition, lossless `JsonCodec` round-trips, forgetful-functor validity, and priority relaxation over-approximation soundness.
- Coverage-guided fuzzing (`fuzz/` standalone workspace for local Linux/nightly runs or SSH offloading):
  - `cargo +nightly fuzz run fuzz_xml`
  - `cargo +nightly fuzz run fuzz_codecs`
  - `cargo +nightly fuzz run fuzz_net_engines`
  - Remote Linux runner (preserves `fuzz/target/` and `fuzz/corpus/` caches; reads `UNIPN_FUZZ_REMOTE=user@linux-host`):
    - PowerShell: `.\fuzz\run_remote.ps1 -Seconds 30 -Jobs 8 -IncludeProptest`
    - POSIX shell: `INCLUDE_PROPTEST=1 ./fuzz/run_remote.sh 30 8`
- Pure-English policy: all source files, comments, rustdocs, docs, tests, commits, and PR bodies must stay in English (no CJK characters).
- Zero extra default runtime dependencies: keep default `[dependencies]` strictly limited to `serde` (`serde_json` is optional behind `json`).

Run before opening a PR:

```bash
cargo test
cargo test --no-default-features
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --all-targets --no-default-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
```
