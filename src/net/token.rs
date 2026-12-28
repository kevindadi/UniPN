//! Generic place token algebra decoupled from any concrete token value type.
//!
//! Ordinary P/T nets store `usize` token counts directly. Colored and numeric
//! token nets store [`TokenBag<V>`] multisets. Any type implementing
//! [`PlaceTokens`] can serve as the per-place slot in [`Marking<T>`](super::Marking).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Minimal contract satisfied by any per-place token container stored in
/// [`Marking<T>`](super::Marking).
pub trait PlaceTokens: Clone {
    /// Whether this place currently holds no tokens.
    fn is_empty_place(&self) -> bool;

    /// Total discrete token count when statically known (`None` for symbolic terms).
    fn token_count(&self) -> Option<usize>;
}

/// Algebraic operations over a per-place token container (ordinary `usize`
/// counts, colored/data [`TokenBag<V>`] multisets, or custom domain tokens).
pub trait TokenAlgebra: PlaceTokens + Sized {
    /// The zero/empty token value for a place.
    fn empty() -> Self;

    /// Whether `self` is pointwise covered by (less than or equal to) `available`.
    fn is_covered_by(&self, available: &Self) -> bool;

    /// Add `other` to `self`, returning `None` on arithmetic overflow.
    fn checked_add_tokens(&self, other: &Self) -> Option<Self>;

    /// Subtract `other` from `self`, returning `None` if `other` is not covered by `self`.
    fn checked_sub_tokens(&self, other: &Self) -> Option<Self>;

    /// Add `other` to `self`, clamping to `capacity` when finite and returning
    /// `(updated, overflowed)`.
    fn saturating_add_capped(&self, other: &Self, capacity: Option<usize>) -> (Self, bool);
}

impl PlaceTokens for usize {
    fn is_empty_place(&self) -> bool {
        *self == 0
    }

    fn token_count(&self) -> Option<usize> {
        Some(*self)
    }
}

impl TokenAlgebra for usize {
    fn empty() -> Self {
        0
    }

    fn is_covered_by(&self, available: &Self) -> bool {
        *self <= *available
    }

    fn checked_add_tokens(&self, other: &Self) -> Option<Self> {
        self.checked_add(*other)
    }

    fn checked_sub_tokens(&self, other: &Self) -> Option<Self> {
        self.checked_sub(*other)
    }

    fn saturating_add_capped(&self, other: &Self, capacity: Option<usize>) -> (Self, bool) {
        let sum = self.saturating_add(*other);
        let overflow_usize = self.checked_add(*other).is_none();
        match capacity {
            Some(cap) if sum > cap => (cap, true),
            Some(cap) if overflow_usize => (cap, true),
            _ => (sum, overflow_usize),
        }
    }
}

/// Finite multiset (bag) of typed tokens stored inside a colored/data place.
///
/// Zero-count entries are never retained, so structural equality (`Eq`) and
/// hashing (`Hash`) are canonical across insertion/removal histories.
/// Serializes as a canonical sorted array of `(value, count)` pairs so non-string
/// keys (such as `DataVal`) round-trip cleanly through JSON and other formats.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TokenBag<V: Ord> {
    counts: BTreeMap<V, usize>,
}

impl<V: Ord + Serialize> Serialize for TokenBag<V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.counts.iter())
    }
}

impl<'de, V: Ord + Deserialize<'de>> Deserialize<'de> for TokenBag<V> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let entries: Vec<(V, usize)> = Vec::deserialize(deserializer)?;
        let mut bag = Self::new();
        for (value, count) in entries {
            bag.insert(value, count);
        }
        Ok(bag)
    }
}

impl<V: Ord> Default for TokenBag<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V: Ord> TokenBag<V> {
    /// Create an empty token bag.
    pub fn new() -> Self {
        Self {
            counts: BTreeMap::new(),
        }
    }

    /// Create a bag holding a single occurrence of `value`.
    pub fn singleton(value: V) -> Self {
        let mut bag = Self::new();
        bag.insert(value, 1);
        bag
    }

    /// Build a bag by counting every token yielded by `iter`.
    pub fn from_tokens(iter: impl IntoIterator<Item = V>) -> Self {
        let mut bag = Self::new();
        for token in iter {
            bag.insert(token, 1);
        }
        bag
    }

    /// Build a bag from explicit `(value, count)` multiplicities, dropping zeros.
    pub fn from_counts(map: BTreeMap<V, usize>) -> Self {
        let counts = map.into_iter().filter(|(_, count)| *count > 0).collect();
        Self { counts }
    }

    /// Add `count` copies of `value` (saturating on `usize::MAX`; `0` is ignored).
    pub fn insert(&mut self, value: V, count: usize) {
        if count == 0 {
            return;
        }
        let slot = self.counts.entry(value).or_insert(0);
        *slot = slot.saturating_add(count);
    }

    /// Remove exactly `count` copies of `value`; returns `false` without
    /// mutating the bag if fewer than `count` copies are present.
    pub fn remove(&mut self, value: &V, count: usize) -> bool {
        if count == 0 {
            return true;
        }
        let Some(existing) = self.counts.get_mut(value) else {
            return false;
        };
        if *existing < count {
            return false;
        }
        *existing -= count;
        if *existing == 0 {
            self.counts.remove(value);
        }
        true
    }

    /// Whether the bag holds at least `count` copies of `value`.
    pub fn contains(&self, value: &V, count: usize) -> bool {
        self.count_of(value) >= count
    }

    /// Multiplicity of `value` (`0` if absent).
    pub fn count_of(&self, value: &V) -> usize {
        self.counts.get(value).copied().unwrap_or(0)
    }

    /// Whether no tokens are present in the bag.
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    /// Total number of tokens across all distinct values (saturating).
    pub fn total_count(&self) -> usize {
        self.counts
            .values()
            .copied()
            .fold(0usize, usize::saturating_add)
    }

    /// Read-only view of all non-zero `(value, count)` entries.
    pub fn entries(&self) -> &BTreeMap<V, usize> {
        &self.counts
    }

    /// Iterate over all distinct token values in canonical order.
    pub fn distinct_values(&self) -> impl Iterator<Item = &V> {
        self.counts.keys()
    }

    /// Remove all tokens from this bag.
    pub fn clear(&mut self) {
        self.counts.clear();
    }

    /// Return the multiset union of `self` and `other`, or `None` on overflow.
    pub fn checked_add_bag(&self, other: &Self) -> Option<Self>
    where
        V: Clone,
    {
        let mut out = self.counts.clone();
        for (value, &count) in &other.counts {
            let slot = out.entry(value.clone()).or_insert(0);
            *slot = slot.checked_add(count)?;
        }
        Some(Self { counts: out })
    }

    /// Return the multiset difference `self - other`, or `None` if any token
    /// multiplicity in `other` exceeds `self`.
    pub fn checked_sub_bag(&self, other: &Self) -> Option<Self>
    where
        V: Clone,
    {
        let mut out = self.counts.clone();
        for (value, &count) in &other.counts {
            let existing = out.get_mut(value)?;
            if *existing < count {
                return None;
            }
            *existing -= count;
            if *existing == 0 {
                out.remove(value);
            }
        }
        Some(Self { counts: out })
    }
}

impl<V: Clone + Ord> PlaceTokens for TokenBag<V> {
    fn is_empty_place(&self) -> bool {
        self.is_empty()
    }

    fn token_count(&self) -> Option<usize> {
        Some(self.total_count())
    }
}

impl<V: Clone + Ord> TokenAlgebra for TokenBag<V> {
    fn empty() -> Self {
        Self::new()
    }

    fn is_covered_by(&self, available: &Self) -> bool {
        self.counts
            .iter()
            .all(|(val, &cnt)| available.count_of(val) >= cnt)
    }

    fn checked_add_tokens(&self, other: &Self) -> Option<Self> {
        self.checked_add_bag(other)
    }

    fn checked_sub_tokens(&self, other: &Self) -> Option<Self> {
        self.checked_sub_bag(other)
    }

    fn saturating_add_capped(&self, other: &Self, capacity: Option<usize>) -> (Self, bool) {
        let mut out = self.clone();
        let mut overflowed = false;
        let mut current = out.total_count();
        if let Some(cap) = capacity
            && current > cap
        {
            overflowed = true;
            let mut excess = current - cap;
            let vals: Vec<V> = out.distinct_values().cloned().collect();
            for v in vals.into_iter().rev() {
                if excess == 0 {
                    break;
                }
                let drop_n = out.count_of(&v).min(excess);
                let _ = out.remove(&v, drop_n);
                excess -= drop_n;
            }
            current = cap;
        }
        for (val, &cnt) in &other.counts {
            if cnt == 0 {
                continue;
            }
            match capacity {
                Some(cap) => {
                    let room = cap.saturating_sub(current);
                    let take = cnt.min(room);
                    if take < cnt {
                        overflowed = true;
                    }
                    if take > 0 {
                        out.insert(val.clone(), take);
                        current = current.saturating_add(take);
                    }
                }
                None => {
                    if out.count_of(val).checked_add(cnt).is_none() {
                        overflowed = true;
                    }
                    out.insert(val.clone(), cnt);
                    current = current.saturating_add(cnt);
                }
            }
        }
        (out, overflowed)
    }
}
