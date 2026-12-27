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
    L0["Layer 0: net (Structural Core)<br/>Net, Place, Transition, Arc (6 ArcDir), Marking, IncidenceMatrix, NetBuilder"]
    L1["Layer 1: universal (Intermediate Model & Profile Lattice)<br/>UniversalModel, UnipnProfile, Interval, DataVal, TimingSpec, Distribution, ColorSort"]
    L2["Layer 2: Projections, Codecs & Backends<br/>forget_* / to_timed_skeleton + DegradationReport<br/>ExternalCodec (PNML, Tina, LoLA, Romeo, TAPAAL, ORIS) + PnBackend + IdMap"]
    L3["Layer 3: analysis (Net-Agnostic Engines)<br/>explore, por, invariants, temporal (CTL/LTL), refinement, obligations, tpn (DBM SCG)"]

    L0 --> L1
    L1 --> L2
    L1 --> L3
    L2 --> L3
```

### Layer 0 — `src/net/`

Fixed graph skeleton and algebraic substrate:
- `Place<PK>`, `Transition<TK>`, `Arc<AK>` with contiguous `PlaceId` / `TransitionId`.
- Six `ArcDir` variants: `Input`, `Output`, `Read`, `Inhibitor`, `Reset`, and `Broadcast { to }`.
- Separate `Marking(Vec<usize>)` and `State<E>`, derived `Incidence` / `IncidenceMatrix`, structural firing primitives (`firing.rs`), and role/label traits (`roles.rs`, `labels.rs`).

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

- **Discrete LPN subset**: `Pt`, `ExtendedArcs`, `Labeled`, `Priority` (`CapacityPolicy::{Reject, Clamp}`, `PriorityView`).
- **Timed & Stochastic subset (GTSPN)**: `Interval` / `UpperBound`, `ClockPolicy::{EnablingMemory, AgeMemory, Resampling}`, `TimingSpec`, `ArcTiming`, and `Distribution` (every valid distribution induces a canonical `support_enclosure() -> (Interval, ApproximationKind)`).
- **Color & Data subset (CPN / HLPN)**: `ColorSort`, `DataVal`, `Expr`, `BoolExpr`, `VarUpdate`, `ArcDataSpec`, `TransitionDataSpec`, and `DataStoreSpec`.

### Layer 2 — Forgetful Functors, Soundness Matrix, Codecs, and Backends

Cross-profile conversions never drop semantics silently. Every projection appends entries to `DegradationReport`, folded using the `ApproximationKind` lattice (`Exact < Extension < {OverApprox, UnderApprox} < Incomplete`).

| Projection / Export | Approximation | Safety (Deadlock / Bounds) | Liveness / Refinement |
| :--- | :--- | :--- | :--- |
| Matching profile round-trip | `Exact` | Sound | Sound |
| Metadata-only annotation | `Extension` | Sound | Sound |
| `forget_stochastic` (keep `support`) | `OverApprox` | Sound | `Unknown` |
| `forget_timing` / `forget_priorities` | `OverApprox` | Sound | `Unknown` |
| `forget_data` / `forget_color` | `OverApprox` | Sound | `Unknown` |
| Invalid distribution / unsupported arc | `Incomplete` | `Unknown` | `Unknown` |

External tool interoperability lives behind two traits and versioned envelopes:
- **`ExternalCodec`**: zero-dependency bidirectional codecs (`PnmlCodec`, `TinaCodec`, `LolaCodec`, `RomeoCodec`, `TapaalCodec`, `OrisCodec`) plus optional lossless **`JsonCodec`** (`unipn-model/1`, feature `json`) returning `(model_or_text, IdMap, DegradationReport)`.
- **Validation & report envelopes**: `UniversalModel::validate()` / `validate_all()` enforce ID alignment, marking length, arc endpoints/weights, timing specs, color sorts, and data domains before export or after import. `UnipnReportEnvelope<T>` (`unipn-report/1`) wraps serializable analysis payloads while keeping domain-specific formats (such as SARIF 2.1.0) in downstream callers.
- **`PnBackend`**: uniform verification contract (`BuiltinLpnBackend` included) returning `BackendVerdict`, `BackendTraceStep` witness steps, and `DegradationReport`. Callers resolve witness IDs through `IdMap` back to their own source spans.

### Layer 3 — `src/analysis/` (Net-Agnostic Engines)

- **`explore` / `por`**: BFS/DFS reachability and Ample-set partial-order reduction (`C0`–`C3`).
- **`invariants`**: exact `i128` Farkas elimination for minimal-support P-/T-semiflows and conservative invariant status checks.
- **`temporal`**: CTL fixpoint checking, GBA-based fair-LTL checking, non-vacuity checks, and counterexample explanations.
- **`refinement`**: stuttering simulation checking with deadlock and lock-divergence guards.
- **`obligations`**: abstract `ObligationStateView` contract decoupling temporal bug checks (`BugKind`) from any specific state representation.
- **`tpn`** (feature `timed`): Merlin-Farber dense-time DBM state-class graph operating directly on `UniversalNet` via `UniversalModel::to_timed_skeleton`.
