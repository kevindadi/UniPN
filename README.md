# UniPN

UniPN is a **pure intermediate-layer Petri-net library** written in Rust with `serde` as its only runtime dependency.

It intentionally implements **no tool-specific Petri-net frontends** (no dedicated P/T, CVN, HLN, PTPN, TPN, or labeled wrapper crates). Instead, every Petri-net family is represented as a composable profile slice over one model (`UniversalModel`), connected to external tools via explicit forgetful functors, zero-dependency format codecs, and pluggable solver backend traits.

## Features

- **Generic unified intermediate representation** (`universal::UniversalModel` over `net::Net` with `Marking<T>`, `TokenBag<V>`, and unified `TokenInit`): ordinary P/T, extended arcs (`Read`, `Inhibitor`, `Reset`, `Broadcast`), labels/roles, static priorities, dense-time and parametric intervals (`ParamInterval`), arc age intervals, stochastic delay distributions, token color sorts, structured arc binding/output terms (`InputArcTerm`, `TokenOutputTerm`), data guards/updates, and symbolic parameters (`Expr::Param`, `ParamSpec`, `instantiate()`).
- **Explicit degradation ledger** (`DegradationReport`, `ApproximationKind`): every lossy projection (`forget_parametric`, `forget_*`, `to_timed_skeleton`) or format export records what changed and its soundness polarity (`Exact`, `Extension`, `OverApprox`, `UnderApprox`, `Incomplete`).
- **Six bidirectional external codecs** (`ExternalCodec` + `IdMap`): ISO/IEC 15909 **PNML**, **Tina** `.net`, **LoLA** `.lola`, **Romeo** `.xml`, **TAPAAL** `.tapn`, and **ORIS** STPN XML, plus an optional lossless **`JsonCodec`** (`unipn-model/2`, feature `json`) and structural validator (`UniversalModel::validate`).
- **Versioned JSON envelopes** (`UnipnJsonEnvelope`, `UnipnReportEnvelope`): schema-tagged model (`unipn-model/2`) and analysis report (`unipn-report/1`) serialization with zero extra default runtime dependencies.
- **Pluggable verification backends** (`PnBackend`, `BuiltinLpnBackend`, `BuiltinHigherOrderBackend`) with witness ID resolution back to caller provenance.
- **Net-agnostic analysis engines** (`analysis`): action-generic `TransitionSystem` / `explore_ts`, reachability exploration, Ample-set partial-order reduction (`por`), Farkas P-/T-semiflow invariants, CTL/fair-LTL checking, stuttering refinement, generic `ObligationStateView` checking, native DPN/numeric-token CPN execution (`HigherOrderNetView`), and optional dense-time DBM state-class graphs (`timed` feature, including joint `Time + Data/Color` via `TimedStateClass` / `explore_timed_higher_order`).

## Usage

```toml
# Default (includes dense-time DBM state-class graph)
unipn = { git = "https://github.com/kevindadi/UniPN" }

# Discrete-only consumers
unipn = { git = "https://github.com/kevindadi/UniPN", default-features = false }

# Enable lossless unipn-model/2 JsonCodec (adds optional serde_json)
unipn = { git = "https://github.com/kevindadi/UniPN", features = ["json"] }
```

```rust
use unipn::{
    BuiltinLpnBackend, ExternalCodec, Interval, PnBackend, PnmlCodec, QuerySpec, TimingSpec,
    UniversalBuilder,
};

let mut b = UniversalBuilder::new();
let p0 = b.add_labeled_place("p0", "Ready", 1);
let p1 = b.add_labeled_place("p1", "Done", 0);
let t0 = b.add_timed_transition("t0", "step", TimingSpec::interval(Interval::closed(1, 3)));
b.add_input(p0, t0, 1);
b.add_output(t0, p1, 1);

let model = b.build_model();
let (pnml, _id_map, export_deg) = PnmlCodec.export(&model).unwrap();
let result = BuiltinLpnBackend::default().verify(&model, &QuerySpec::DeadlockFreedom);
assert!(!export_deg.is_exact()); // PNML explicitly records dropped TimingSpec
let _ = (pnml, result);
```

## Examples

Runnable, self-checking examples under `examples/` cover every model profile and codec:

| Example | Profile | Command |
| --- | --- | --- |
| [`pt_net.rs`](examples/pt_net.rs) | `Pt` (Farkas invariants, LoLA/PNML) | `cargo run --example pt_net` |
| [`lpn_extended_arcs.rs`](examples/lpn_extended_arcs.rs) | `Pt \| ExtendedArcs \| Labeled \| Priority` | `cargo run --example lpn_extended_arcs` |
| [`timed_lpn.rs`](examples/timed_lpn.rs) | `Pt \| ExtendedArcs \| Labeled \| Time` (DBM SCG) | `cargo run --example timed_lpn` |
| [`gtspn_stochastic.rs`](examples/gtspn_stochastic.rs) | `Pt \| Labeled \| Priority \| Time \| ArcTime \| Stochastic` | `cargo run --example gtspn_stochastic` |
| [`dpn_data_petri_net.rs`](examples/dpn_data_petri_net.rs) | `Pt \| Labeled \| Data` | `cargo run --example dpn_data_petri_net` |
| [`cpn_numeric_tokens.rs`](examples/cpn_numeric_tokens.rs) | `Pt \| ExtendedArcs \| Labeled \| Color \| Data` | `cargo run --example cpn_numeric_tokens` |
| [`timed_dpn_cpn.rs`](examples/timed_dpn_cpn.rs) | `Pt \| ExtendedArcs \| Labeled \| Time \| Color \| Data` (joint DBM SCG) | `cargo run --example timed_dpn_cpn` |
| [`parametric_net.rs`](examples/parametric_net.rs) | `Pt \| Labeled \| Time \| Parametric` | `cargo run --example parametric_net` |
| [`interchange_json_and_codecs.rs`](examples/interchange_json_and_codecs.rs) | Multi-profile `unipn-model/2` JSON + all 6 codecs | `cargo run --features json --example interchange_json_and_codecs` |

## Documentation

Only two focused documents are maintained in this repository:

- [Architecture (`doc/architecture.md`)](doc/architecture.md) — 4-layer library structure, profile product lattice, forgetful functors, soundness matrix, and interoperability boundaries.
- [Developer Guide (`doc/developer.md`)](doc/developer.md) — building `UniversalModel`, writing `ExternalCodec` / `PnBackend` adapters, calling analysis engines, feature flags, and verification commands.

## Checks

Run unit, integration, and `proptest` differential suites locally:

```bash
cargo test
cargo test --no-default-features
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo clippy --all-targets --no-default-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features
```

Coverage-guided `cargo-fuzz` targets (`fuzz_xml`, `fuzz_codecs`, `fuzz_net_engines`) live under `fuzz/` for local Linux/nightly runs or SSH offloading via `fuzz/run_remote.ps1` / `fuzz/run_remote.sh` (`UNIPN_FUZZ_REMOTE=user@linux-host`).

## License

MIT
