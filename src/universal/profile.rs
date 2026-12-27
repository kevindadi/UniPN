//! Composable feature profiles and explicit degradation tracking for [`UniversalModel`](super::UniversalModel).
//!
//! Every Petri-net family supported by UniPN is described as a subset of
//! [`ProfileFlag`] bits inside [`UnipnProfile`]. When a model is lifted into
//! [`UniversalModel`](super::UniversalModel) or projected down to a simpler
//! formalism (for example via [`UniversalModel::forget_to_lpn`](super::UniversalModel::forget_to_lpn)
//! or [`UniversalModel::to_timed_skeleton`](super::UniversalModel::to_timed_skeleton)),
//! every lost feature is recorded in a [`DegradationReport`] with an explicit
//! [`ApproximationKind`] so downstream verifiers never mistake an
//! approximation for an exact equivalence.

use std::ops::{BitOr, BitOrAssign};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Individual feature flags that compose into a [`UnipnProfile`].
///
/// The first four flags (`Pt`, `ExtendedArcs`, `Labeled`, `Priority`) belong
/// to the discrete LPN superclass implemented in this module. The remaining flags
/// reserve stable identifiers for the timed/stochastic (GTSPN) and
/// color/data (CPN/HLPN) extensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ProfileFlag {
    /// Ordinary Place/Transition net structure and discrete token counts.
    Pt,
    /// Read, inhibitor, reset, and broadcast arcs beyond ordinary input/output.
    ExtendedArcs,
    /// Semantic node labels and concurrency role annotations.
    Labeled,
    /// Static transition preemption priorities.
    Priority,
    /// Transition timing constraints (reserved for GTSPN).
    Time,
    /// Arc age intervals (reserved for GTSPN).
    ArcTime,
    /// Firing delay distributions and stochastic weights (reserved for GTSPN).
    Stochastic,
    /// Colored token sorts and multiset arc expressions (reserved for CPN).
    Color,
    /// Variables, guards, updates, and scopes (CPN/HLPN).
    Data,
    /// Symbolic parameters in initial markings, capacities, weights, guards, or timing bounds.
    Parametric,
}

impl ProfileFlag {
    /// All profile flags in canonical bit order.
    pub const ALL: &'static [ProfileFlag] = &[
        Self::Pt,
        Self::ExtendedArcs,
        Self::Labeled,
        Self::Priority,
        Self::Time,
        Self::ArcTime,
        Self::Stochastic,
        Self::Color,
        Self::Data,
        Self::Parametric,
    ];

    /// The single-bit mask corresponding to this flag.
    pub const fn bit(self) -> u16 {
        match self {
            Self::Pt => 1 << 0,
            Self::ExtendedArcs => 1 << 1,
            Self::Labeled => 1 << 2,
            Self::Priority => 1 << 3,
            Self::Time => 1 << 4,
            Self::ArcTime => 1 << 5,
            Self::Stochastic => 1 << 6,
            Self::Color => 1 << 7,
            Self::Data => 1 << 8,
            Self::Parametric => 1 << 9,
        }
    }
}

/// Bitset of active [`ProfileFlag`] features carried by a [`UniversalModel`](super::UniversalModel).
///
/// Serializes as a sorted JSON array of flag names (for example `["Pt", "Labeled"]`)
/// and deduplicates entries on deserialization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UnipnProfile {
    bits: u16,
}

impl UnipnProfile {
    /// No feature flags enabled.
    pub const EMPTY: Self = Self { bits: 0 };

    /// Ordinary Place/Transition net profile.
    pub const PT: Self = Self::from_flag(ProfileFlag::Pt);

    /// Labeled Place/Transition net profile (`Pt | Labeled`).
    pub const LPN: Self = Self {
        bits: ProfileFlag::Pt.bit() | ProfileFlag::Labeled.bit(),
    };

    const LPN_MASK: u16 = ProfileFlag::Pt.bit()
        | ProfileFlag::ExtendedArcs.bit()
        | ProfileFlag::Labeled.bit()
        | ProfileFlag::Priority.bit();

    /// Construct a profile containing only `flag`.
    pub const fn from_flag(flag: ProfileFlag) -> Self {
        Self { bits: flag.bit() }
    }

    /// Whether no flags are set.
    pub const fn is_empty(self) -> bool {
        self.bits == 0
    }

    /// Whether `flag` is enabled in this profile.
    pub const fn contains(self, flag: ProfileFlag) -> bool {
        (self.bits & flag.bit()) != 0
    }

    /// Enable `flag` in place.
    pub fn insert(&mut self, flag: ProfileFlag) {
        self.bits |= flag.bit();
    }

    /// Disable `flag` in place.
    pub fn remove(&mut self, flag: ProfileFlag) {
        self.bits &= !flag.bit();
    }

    /// Return a copy of this profile with `flag` enabled.
    pub const fn with(self, flag: ProfileFlag) -> Self {
        Self {
            bits: self.bits | flag.bit(),
        }
    }

    /// Return a copy of this profile with `flag` disabled.
    pub const fn without(self, flag: ProfileFlag) -> Self {
        Self {
            bits: self.bits & !flag.bit(),
        }
    }

    /// Return the union of two profiles.
    pub const fn union(self, other: Self) -> Self {
        Self {
            bits: self.bits | other.bits,
        }
    }

    /// Return flags present in `self` but absent from `other`.
    pub const fn difference(self, other: Self) -> Self {
        Self {
            bits: self.bits & !other.bits,
        }
    }

    /// Whether `self` and `other` share at least one flag.
    pub const fn intersects(self, other: Self) -> bool {
        (self.bits & other.bits) != 0
    }

    /// Return all enabled flags in canonical order.
    pub fn flags(self) -> Vec<ProfileFlag> {
        ProfileFlag::ALL
            .iter()
            .copied()
            .filter(|&flag| self.contains(flag))
            .collect()
    }

    /// Whether every enabled flag lies within the discrete LPN subset
    /// (`Pt`, `ExtendedArcs`, `Labeled`, `Priority`).
    pub const fn is_lpn_subset(self) -> bool {
        (self.bits & !Self::LPN_MASK) == 0
    }

    /// Whether extended arc kinds (read, inhibitor, reset, broadcast) are present.
    pub const fn has_extended_arcs(self) -> bool {
        self.contains(ProfileFlag::ExtendedArcs)
    }

    /// Whether static transition priorities are present.
    pub const fn has_priority(self) -> bool {
        self.contains(ProfileFlag::Priority)
    }

    /// Whether transition or arc timing constraints are present.
    pub const fn has_timing(self) -> bool {
        self.contains(ProfileFlag::Time) || self.contains(ProfileFlag::ArcTime)
    }

    /// Whether stochastic delay distributions or weights are present.
    pub const fn has_stochastic(self) -> bool {
        self.contains(ProfileFlag::Stochastic)
    }

    /// Whether color sorts or data guards/updates are present.
    pub const fn has_color_or_data(self) -> bool {
        self.contains(ProfileFlag::Color) || self.contains(ProfileFlag::Data)
    }

    /// Whether uninstantiated symbolic parameters are present.
    pub const fn has_parametric(self) -> bool {
        self.contains(ProfileFlag::Parametric)
    }
}

impl From<ProfileFlag> for UnipnProfile {
    fn from(flag: ProfileFlag) -> Self {
        Self::from_flag(flag)
    }
}

impl BitOr for UnipnProfile {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl BitOr<ProfileFlag> for UnipnProfile {
    type Output = Self;

    fn bitor(self, rhs: ProfileFlag) -> Self::Output {
        self.with(rhs)
    }
}

impl BitOrAssign for UnipnProfile {
    fn bitor_assign(&mut self, rhs: Self) {
        self.bits |= rhs.bits;
    }
}

impl BitOrAssign<ProfileFlag> for UnipnProfile {
    fn bitor_assign(&mut self, rhs: ProfileFlag) {
        self.insert(rhs);
    }
}

impl BitOr for ProfileFlag {
    type Output = UnipnProfile;

    fn bitor(self, rhs: Self) -> Self::Output {
        UnipnProfile::from_flag(self).with(rhs)
    }
}

impl BitOr<UnipnProfile> for ProfileFlag {
    type Output = UnipnProfile;

    fn bitor(self, rhs: UnipnProfile) -> Self::Output {
        rhs.with(self)
    }
}

impl Serialize for UnipnProfile {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.flags().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for UnipnProfile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let flags = Vec::<ProfileFlag>::deserialize(deserializer)?;
        let mut profile = Self::EMPTY;
        for flag in flags {
            profile.insert(flag);
        }
        Ok(profile)
    }
}

/// Soundness classification of a model lift, projection, or degradation step.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApproximationKind {
    /// Behavior is preserved identically.
    #[default]
    Exact,
    /// Metadata or structure was added without altering semantics.
    Extension,
    /// Resulting behavior is a superset of the original (may admit spurious paths).
    OverApprox,
    /// Resulting behavior is a subset of the original (may omit valid paths).
    UnderApprox,
    /// Neither an over- nor an under-approximation (for example mixed losses or
    /// unsupported semantics).
    Incomplete,
}

impl ApproximationKind {
    /// Join two approximation kinds in the soundness lattice.
    ///
    /// `Exact` is the identity element, `Incomplete` is top, `Extension`
    /// yields to `OverApprox` and `UnderApprox`, and combining `OverApprox`
    /// with `UnderApprox` produces `Incomplete`.
    pub const fn combine(self, other: Self) -> Self {
        match (self, other) {
            (Self::Exact, x) | (x, Self::Exact) => x,
            (Self::Incomplete, _) | (_, Self::Incomplete) => Self::Incomplete,
            (Self::OverApprox, Self::UnderApprox) | (Self::UnderApprox, Self::OverApprox) => {
                Self::Incomplete
            }
            (Self::OverApprox, _) | (_, Self::OverApprox) => Self::OverApprox,
            (Self::UnderApprox, _) | (_, Self::UnderApprox) => Self::UnderApprox,
            (Self::Extension, Self::Extension) => Self::Extension,
        }
    }
}

/// A single recorded semantic change or information loss.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DegradationEntry {
    /// Name of the pass or conversion that produced this entry.
    pub pass: String,
    /// Profile flag dropped by this step, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped_profile: Option<ProfileFlag>,
    /// Soundness classification of this change.
    pub kind: ApproximationKind,
    /// Human-readable explanation of what changed.
    pub detail: String,
}

/// Ordered ledger of [`DegradationEntry`] items accumulated across passes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DegradationReport {
    pub entries: Vec<DegradationEntry>,
}

impl DegradationReport {
    /// Create an empty (exact) report.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether no degradation entries have been recorded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether the combined approximation kind is [`ApproximationKind::Exact`].
    pub fn is_exact(&self) -> bool {
        self.overall_kind() == ApproximationKind::Exact
    }

    /// Fold all entry kinds together using [`ApproximationKind::combine`].
    pub fn overall_kind(&self) -> ApproximationKind {
        self.entries
            .iter()
            .fold(ApproximationKind::Exact, |acc, entry| {
                acc.combine(entry.kind)
            })
    }

    /// Append a pre-built entry.
    pub fn push(&mut self, entry: DegradationEntry) {
        self.entries.push(entry);
    }

    /// Construct and append a new degradation entry.
    pub fn record(
        &mut self,
        pass: impl Into<String>,
        dropped_profile: Option<ProfileFlag>,
        kind: ApproximationKind,
        detail: impl Into<String>,
    ) {
        self.entries.push(DegradationEntry {
            pass: pass.into(),
            dropped_profile,
            kind,
            detail: detail.into(),
        });
    }

    /// Append all entries from `other` in order.
    pub fn extend(&mut self, other: DegradationReport) {
        self.entries.extend(other.entries);
    }
}
