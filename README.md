# UniPN

UniPN is a **pure schema-generic intermediate-layer Petri-net library** written in Rust with `serde` as its only default runtime dependency.

It intentionally ships **zero hardcoded domain types or domain-specific traits** (no built-in lock, thread, condvar, basic-block, CPU-core, or source-span concepts). Instead, every Petri-net formalism is expressed as a zero-overhead [`NetSchema`] instantiation—either a custom marker struct via `define_net_schema!` or the built-in interchangeable `UniversalSchema`—processed by shared graph, analysis, codec, and verification engines.

## Features

- **Schema-generic structural core (`net`)**:
  - `NetSchema` trait with 13 associated types (`Token`, `PlaceLabel`, `Capacity`, `PlaceExt`, `TransitionLabel`, `Priority`, `Timing`, `Guard`, `Update`, `TransitionExt`, `ArcTiming`, `ArcInscription`, `ArcExt`). Unused dimensions default to zero-sized `()` (zero bytes per node/arc).
  - Declarative `define_net_schema!` macro (arbitrary field subsets and orderings) plus built-in schemas: `PtSchema`, `LabeledSchema`, `PriorityTimedSchema`, and `GuardedSchema`.
  - Pure mathematical capability traits: `PlaceCapacity` (`BoundedCapacity`, `CapacityPolicy::{Reject, Clamp}`), `TransitionPriority`, `TransitionTiming<Time>`, `GuardPredicate<Ctx>` / `GuardVerdict` (`FnGuard`), and `StateUpdater<Ctx>` (`FnUpdater`).
  - Generic dense/symbolic `Interval<T>` and `UpperBound<T>` supporting `u64`, `i64`, or any custom `Ord` type.
  - Zero-overhead `StatefulNet<'a, S, E>` for extra-state guards/updaters and `PriorityView<'a, S>` for static priority preemption over any `Net<S>`.
  - Six `ArcDir` semantics (`Input`, `Output`, `Read`, `Inhibitor`, `Reset`, `Broadcast { to }`) with canonical two-phase atomic firing.
- **Universal interchangeable IR (`universal`)**:
  - `UniversalSchema<PL, TL, PE, TE, AE>` and `UniversalModel` unify P/T, extended arcs, labels, static priorities, dense-time/parametric intervals, arc age intervals, stochastic delay distributions, color sorts, structured arc terms, data guards/updates, and symbolic parameters.
  - `UniversalModel::lift_from` lifts any custom `Net<S>` into `UniversalModel<String, String>` for external codec export.
  - Explicit degradation ledger (`DegradationReport`, `ApproximationKind`) tracking every projection (`forget_*`, `to_timed_skeleton`, `instantiate`) and format export.
- **Six bidirectional external codecs** (`ExternalCodec` + `IdMap`): ISO/IEC 15909 **PNML**, **Tina** `.net`, **LoLA** `.lola`, **Romeo** `.xml`, **TAPAAL** `.tapn`, and **ORIS** STPN XML, plus optional lossless **`JsonCodec`** (`unipn-model/3`, feature `json`) and structural validator (`UniversalModel::validate`).
- **Pluggable verification backends** (`PnBackend`, `BuiltinLpnBackend`, `BuiltinHigherOrderBackend`) with explicit `verify_with_deadlock` predicates (no hardcoded terminal place role) and witness ID resolution back to caller provenance.
- **Schema-agnostic analysis engines (`analysis`)**: `TransitionSystem` / `explore_ts`, `ObservableTransitionSystem`, `PorExplorer` (`StructuralArcIndependence`, `PriorityIndependence`, `DataVarIndependence`, `UnionIndependence`), Farkas P-/T-semiflow invariants, `check_net_state_equation_reachability`, CTL/fair-LTL checking, stuttering refinement (`tau_divergences`), domain-agnostic `ObligationSpec` / `FairnessAttribution` checking, label-level partitioning/queries, `HigherOrderNetView`, and optional dense-time DBM state-class graphs (`timed` feature, operating directly on any `Net<S>` where `S::Timing: TransitionTiming<u64>`).

## Usage

```toml
# Default (includes dense-time DBM state-class graph)
unipn = { git = "https://github.com/kevindadi/UniPN" }

# Discrete-only consumers
unipn = { git = "https://github.com/kevindadi/UniPN", default-features = false }

# Enable lossless unipn-model/3 JsonCodec (adds optional serde_json)
unipn = { git = "https://github.com/kevindadi/UniPN", features = ["json"] }
```

```rust
use unipn::{
    BoundedCapacity, Interval, NetBuilder, PriorityTimedSchema, Semantics,
};

let mut b: NetBuilder<PriorityTimedSchema> = NetBuilder::new();
let p0 = b.add_place_with("p0", (), BoundedCapacity::unbounded(), (), 1);
let p1 = b.add_place_with("p1", (), BoundedCapacity::reject(1), (), 0);
let t0 = b.add_transition_with("t0", (), 10, Interval::closed(1, 3), (), (), ());
b.add_input(p0, t0, 1);
b.add_output(t0, p1, 1);

let (net, init, ()) = b.into_parts();
assert_eq!(net.with_priority().enabled(&init), vec![t0]);
```

## Examples

Runnable, self-checking examples under `examples/` cover custom schemas, every universal profile, and all codecs:

| Example | Focus | Command |
| --- | --- | --- |
| [`custom_ptpn_schema.rs`](examples/custom_ptpn_schema.rs) | Custom `define_net_schema!` PTPN + `PriorityView` + DBM SCG | `cargo run --all-features --example custom_ptpn_schema` |
| [`custom_labeled_guarded_schema.rs`](examples/custom_labeled_guarded_schema.rs) | Custom labeled/guarded schema + `StatefulNet` (no default features) | `cargo run --no-default-features --example custom_labeled_guarded_schema` |
| [`pt_net.rs`](examples/pt_net.rs) | `PtSchema` (Farkas invariants, LoLA/PNML) | `cargo run --example pt_net` |
| [`lpn_extended_arcs.rs`](examples/lpn_extended_arcs.rs) | `Pt \| ExtendedArcs \| Labeled \| Priority` | `cargo run --example lpn_extended_arcs` |
| [`timed_lpn.rs`](examples/timed_lpn.rs) | `Pt \| ExtendedArcs \| Labeled \| Time` (DBM SCG) | `cargo run --example timed_lpn` |
| [`gtspn_stochastic.rs`](examples/gtspn_stochastic.rs) | `Pt \| Labeled \| Priority \| Time \| ArcTime \| Stochastic` | `cargo run --example gtspn_stochastic` |
| [`dpn_data_petri_net.rs`](examples/dpn_data_petri_net.rs) | `Pt \| Labeled \| Data` | `cargo run --example dpn_data_petri_net` |
| [`cpn_numeric_tokens.rs`](examples/cpn_numeric_tokens.rs) | `Pt \| ExtendedArcs \| Labeled \| Color \| Data` | `cargo run --example cpn_numeric_tokens` |
| [`timed_dpn_cpn.rs`](examples/timed_dpn_cpn.rs) | `Pt \| ExtendedArcs \| Labeled \| Time \| Color \| Data` (joint DBM SCG) | `cargo run --example timed_dpn_cpn` |
| [`parametric_net.rs`](examples/parametric_net.rs) | `Pt \| Labeled \| Time \| Parametric` | `cargo run --example parametric_net` |
| [`interchange_json_and_codecs.rs`](examples/interchange_json_and_codecs.rs) | Multi-profile `unipn-model/3` JSON + all 6 codecs | `cargo run --features json --example interchange_json_and_codecs` |

## Documentation

Only two focused documents are maintained in this repository:

- [Architecture (`doc/architecture.md`)](doc/architecture.md) — 4-layer library structure, `NetSchema` trait model, profile product lattice, forgetful functors, soundness matrix, and interoperability boundaries.
- [Developer Guide (`doc/developer.md`)](doc/developer.md) — defining custom schemas, building `UniversalModel`, writing `ExternalCodec` / `PnBackend` adapters, calling analysis engines, feature flags, and verification commands.

## Checks

Run unit, integration, and `proptest` differential suites locally:

```bash
cargo test
cargo test --no-default-features
cargo test --all-features
cargo test --examples --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --all-targets --no-default-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
```

Coverage-guided `cargo-fuzz` targets (`fuzz_xml`, `fuzz_codecs`, `fuzz_universal_engines`, `fuzz_schema_generics`) live under `fuzz/` for local Linux/nightly runs or SSH offloading via `fuzz/run_remote.ps1` / `fuzz/run_remote.sh` (`UNIPN_FUZZ_REMOTE=user@linux-host`).

## License

MIT
