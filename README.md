# UniPN

Unified generic Petri-net representation and formal verification core shared across `ConcIR` (`HlnNet` / `CvnNet`) and `SPN` (`PtNet`), with zero non-`serde` runtime dependencies.

## Architecture

```mermaid
flowchart TD
    CORE["Net Core: Net(PK, TK, AK), Marking, State, ArcDir::Broadcast, PlaceRole, TransitionRole"]
    PT["pt::PtNet (MIR P/T Net from SPN)"]
    HLN["hln::HlnNet (Colored Threads and Symmetry Canonicalization)"]
    CVN["cvn::CvnNet (ConcIR Verification Net)"]
    TIMED["timed::TimedNet and tpn::TpnNet (DBM Clock Zones)"]
    LAB["labeled::LabeledNet(PL, TL)"]

    CORE --> PT
    CORE --> HLN
    CORE --> CVN
    CORE --> TIMED
    CORE --> LAB

    subgraph ANA["Shared Analysis and Reduction Engines (src/analysis/)"]
        POR["por: Ample-Set Partial-Order Reduction (C0-C3)"]
        TEMP["temporal: CTL, Fair-LTL, Non-Vacuity, NL Explain"]
        OBL["obligations: BugKind Suite and WeakOrderingHazard"]
        REF["refinement: Branch-Pruning Stuttering Simulation"]
        INV["invariants: Farkas P/T-Semiflows"]
    end

    XFER["unipn-transfer: ConcIR AST to CvnNet + Degradation Report"]

    PT --> ANA
    HLN --> ANA
    CVN --> ANA
    XFER --> CVN
```

## Crates & Net Frontends

| Crate / Module | Purpose | Key Types |
| --- | --- | --- |
| `unipn` (`src/net/`) | Shared net model, indexed firing, `Broadcast` arcs, roles | `Net`, `Marking`, `PlaceClass`, `PlaceRole`, `TransitionRole` |
| `src/hln/` | Colored thread/control tokens, symmetry canonicalization | `HlnNet`, `HlnState`, `ControlToken` |
| `src/pt/` | Plain Place/Transition MIR nets consumed by `SPN` | `PtNet`, `PtBuilder`, `TransitionType` |
| `src/cvn/` | Variable-store Verification Nets for `ConcIR` | `CvnNet`, `CvnBuilder` |
| `src/timed/`, `src/tpn/` | Priority timed & Merlin-Farber dense-time DBM nets | `TimedNet`, `TpnNet` |
| `src/analysis/` | Reachability, Ample-set POR, CTL/LTL, `BugKind`, refinement | `explore_por`, `obligations`, `temporal`, `refinement` |
| `unipn-transfer` (`transfer/`) | ConcIR JSON to `CvnNet` converter + explicit degradation tracking | `cvn_from_concir_json`, `LoweringReport` |

Optional timed/DBM state-class code can be disabled for discrete-only consumers:

```toml
unipn = { version = "0.2", default-features = false }
```

## Quick Start & Checks

```bash
cargo test --workspace
cargo test --no-default-features
cargo clippy --workspace --all-targets -- -D warnings
cargo test --manifest-path transfer/schema-sync/Cargo.toml
```

## License

MIT
