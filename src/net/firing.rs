//! Structural firing primitives shared by every frontend.
//!
//! These are the rules that follow from the *arc structure* alone and are
//! therefore the same for P/T, timed, and colored nets: which places a
//! transition demands (with parallel arcs summed), whether read and inhibitor
//! arcs let it through, and how tokens move on firing.
//!
//! What is **not** here is the part each frontend decides for itself — guards,
//! variable updates, clock zones, and what a capacity violation means. That
//! choice is expressed by picking [`Net::produce_outputs_clamped`] or
//! [`Net::produce_outputs_bounded`], and by the frontend's own
//! [`Semantics`](crate::analysis::Semantics) impl.
//!
//! Callers executing extended arcs follow the canonical two-phase atomic firing
//! order: Phase 1 removes `Input` tokens, captures and clears `Broadcast`
//! sources, and applies `Reset`; Phase 2 produces `Output` tokens and delivers
//! captured `Broadcast` moves.

use crate::net::{ArcDir, Marking, Net, PlaceId, TransitionId};

/// A place kind that carries a token capacity.
///
/// The three frontends express capacity differently — a plain field, a field
/// plus a saturation flag, or a value derived from the resource type — so the
/// capacity lookup is a trait on the place kind rather than a fixed field on
/// [`Place`](crate::net::Place).
pub trait PlaceCapacity {
    /// The place's token capacity; `None` = unbounded.
    fn capacity(&self) -> Option<usize>;
}

/// Kind-less nets are unbounded.
impl PlaceCapacity for () {
    fn capacity(&self) -> Option<usize> {
        None
    }
}

impl<PK, TK, AK> Net<PK, TK, AK> {
    /// The aggregate input weight on `place → transition` (0 if no arc).
    pub fn input_weight(&self, place: PlaceId, transition: TransitionId) -> usize {
        self.directed_weight(place, transition, ArcDir::Input)
    }

    /// The aggregate output weight on `transition → place` (0 if no arc).
    pub fn output_weight(&self, place: PlaceId, transition: TransitionId) -> usize {
        self.directed_weight(place, transition, ArcDir::Output)
    }

    fn directed_weight(
        &self,
        place: PlaceId,
        transition: TransitionId,
        direction: ArcDir,
    ) -> usize {
        self.arcs_of(transition, direction)
            .filter(|a| a.place == place)
            .map(|a| a.weight)
            .sum()
    }

    /// Structural enabling: every read arc is satisfied, no inhibitor arc
    /// blocks, and the marking covers the aggregated input demand.
    ///
    /// This is the *whole* enabling condition for a plain P/T or timed net. A
    /// net with guards (CVN) checks this first and then its own predicates.
    ///
    /// The input demand comes pre-summed from the net's arc index, so the cost
    /// is the transition's own arcs and there is no allocation.
    pub fn structurally_enabled(&self, marking: &Marking, transition: TransitionId) -> bool {
        if self
            .input_demand(transition)
            .iter()
            .any(|&(place, count)| marking.tokens(place) < count)
        {
            return false;
        }
        self.arcs_for(transition).all(|arc| match arc.direction {
            ArcDir::Read => marking.tokens(arc.place) >= arc.weight,
            ArcDir::Inhibitor => marking.tokens(arc.place) < arc.weight,
            ArcDir::Input | ArcDir::Output | ArcDir::Reset | ArcDir::Broadcast { .. } => true,
        })
    }

    /// Consume the input tokens of `transition`.
    ///
    /// Saturating: a place that does not hold enough tokens drops to zero
    /// instead of erroring, so callers must establish enabling first (see
    /// [`Net::structurally_enabled`]).
    pub fn consume_inputs(&self, marking: &mut Marking, transition: TransitionId) {
        for arc in self.arcs_of(transition, ArcDir::Input) {
            let current = marking.tokens(arc.place);
            marking.set(arc.place, current.saturating_sub(arc.weight));
        }
    }

    /// Empty every place reached by a reset arc of `transition`.
    pub fn apply_resets(&self, marking: &mut Marking, transition: TransitionId) {
        for arc in self.arcs_of(transition, ArcDir::Reset) {
            marking.set(arc.place, 0);
        }
    }
}

impl<PK: PlaceCapacity, TK, AK> Net<PK, TK, AK> {
    /// Atomically move all tokens currently in each broadcast arc's source place
    /// into its destination `to` (`0` tokens = no-op), clamping to capacity.
    pub fn apply_broadcasts_clamped(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Vec<PlaceId> {
        let mut moves: Vec<(PlaceId, PlaceId, usize)> = Vec::new();
        for arc in self.arcs_for(transition) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let count = marking.tokens(arc.place);
                if count > 0 {
                    marking.set(arc.place, 0);
                    moves.push((arc.place, to, count));
                }
            }
        }
        let mut clamped = Vec::new();
        for (_, to, count) in moves {
            let produced = marking.tokens(to).saturating_add(count);
            match self.capacity_of(to) {
                Some(cap) if produced > cap => {
                    clamped.push(to);
                    marking.set(to, cap);
                }
                _ => {
                    marking.set(to, produced);
                }
            }
        }
        clamped
    }

    /// Atomically move all tokens currently in each broadcast arc's source place
    /// into its destination `to` (`0` tokens = no-op), rejecting if `to` would
    /// exceed its capacity.
    pub fn apply_broadcasts_bounded(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Option<()> {
        let mut moves: Vec<(PlaceId, usize)> = Vec::new();
        for arc in self.arcs_for(transition) {
            if let ArcDir::Broadcast { to } = arc.direction {
                let count = marking.tokens(arc.place);
                if count > 0 {
                    marking.set(arc.place, 0);
                    moves.push((to, count));
                }
            }
        }
        for (to, count) in moves {
            let produced = marking.tokens(to).checked_add(count)?;
            if self.capacity_of(to).is_some_and(|cap| produced > cap) {
                return None;
            }
            marking.set(to, produced);
        }
        Some(())
    }
    /// The capacity of `place`; `None` = unbounded or unknown place.
    pub fn capacity_of(&self, place: PlaceId) -> Option<usize> {
        self.place(place).and_then(|p| p.kind.capacity())
    }

    /// Produce the output tokens of `transition`, clamping any place that would
    /// exceed its capacity.
    ///
    /// Returns the places that were clamped, so a caller that treats clamping
    /// as an anomaly (the timed net's overflow metric) can report them. Firing
    /// itself always succeeds.
    pub fn produce_outputs_clamped(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Vec<PlaceId> {
        let mut clamped = Vec::new();
        for arc in self.arcs_of(transition, ArcDir::Output) {
            let produced = marking.tokens(arc.place).saturating_add(arc.weight);
            match self.capacity_of(arc.place) {
                Some(cap) if produced > cap => {
                    clamped.push(arc.place);
                    marking.set(arc.place, cap);
                }
                _ => {
                    marking.set(arc.place, produced);
                }
            }
        }
        clamped
    }

    /// Produce the output tokens of `transition`, rejecting the firing if any
    /// place would exceed its capacity.
    ///
    /// On `None` the marking may already be partially updated, so the caller
    /// must discard it (which is why the frontends produce into a clone).
    pub fn produce_outputs_bounded(
        &self,
        marking: &mut Marking,
        transition: TransitionId,
    ) -> Option<()> {
        for arc in self.arcs_of(transition, ArcDir::Output) {
            let produced = marking.tokens(arc.place).checked_add(arc.weight)?;
            if self
                .capacity_of(arc.place)
                .is_some_and(|cap| produced > cap)
            {
                return None;
            }
            marking.set(arc.place, produced);
        }
        Some(())
    }
}
