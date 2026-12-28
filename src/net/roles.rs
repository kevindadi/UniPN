//! What a node's *kind* can tell an analysis about the role it plays.
//!
//! These are the questions more than one frontend has to answer the same way.
//! "A thread is stuck" is a shared definition — a control token sitting on a
//! place it cannot leave — but *which* places a thread may rest on is the
//! frontend's own knowledge, so the question is a trait on the kind, exactly
//! like [`PlaceCapacity`](crate::net::PlaceCapacity).
//!
//! Not every frontend answers every question. The timed net's places carry no
//! control/resource split and PTPN classifies schedulability rather than
//! deadlocks, so `TimedPlaceKind` implements neither trait; a bound is only
//! paid where it is used.

use crate::net::{ArcDir, CountMarkingView, Marking, Net, PlaceId, PlaceTokens};

/// A place kind that separates shared resources from control-flow points and
/// knows where a thread may legitimately come to rest.
pub trait PlaceRole {
    /// A shared resource — a lock, a channel, a semaphore — rather than a point
    /// in the control flow.
    fn is_resource(&self) -> bool;

    /// A place a thread legitimately ends on. A token resting here is a
    /// finished thread, not a stuck one.
    ///
    /// Only the annotated answer; [`Net::is_terminal`] additionally accepts a
    /// place no arc can move a token out of, which covers the exits a lowering
    /// left unlabelled.
    fn is_terminal(&self) -> bool;

    /// Whether this place is explicitly annotated as a non-terminal control
    /// point (`Control(BasicBlock)` / `Control(FunctionStart)`), so even a
    /// sink with no outgoing arcs is treated as a stuck control location
    /// rather than a legitimate thread termination point.
    fn is_explicit_non_terminal(&self) -> bool {
        false
    }
}

/// A transition kind that classifies the concurrency operation it stands for.
///
/// The two frontends that implement this disagree on *shape*: P/T's variants
/// carry pointer-analysis payloads (`Lock(alias)`, `AtomicLoad(alias,
/// ordering, …)`) while the CVN's are bare tags, because in ConcIR the resource
/// identity already *is* the place identity. That is why the shared vocabulary
/// is a set of predicates and not a shared enum.
///
/// An operation that fits none of them answers `false` everywhere. P/T's
/// condvar `Wait` is a single transition that both drops and retakes a lock, so
/// it is neither an acquire nor a release; the CVN splits the same operation
/// into `CondvarWaitEnter` and `CondvarReacquire` and classifies both halves.
/// That is a difference in the two lowerings, not in this vocabulary.
pub trait TransitionRole {
    /// Takes a shared resource: a lock, a semaphore permit, a channel message.
    fn is_acquire(&self) -> bool;

    /// Gives a shared resource back.
    fn is_release(&self) -> bool;

    /// Creates a new thread.
    fn is_thread_spawn(&self) -> bool;

    /// Waits for another thread to finish.
    fn is_thread_join(&self) -> bool;

    /// An atomic load, store, or compare-exchange.
    fn is_atomic(&self) -> bool;

    /// A memory access through a raw pointer.
    fn is_unsafe_access(&self) -> bool;

    /// Carries a token onward only once another thread *produces an event*: a
    /// condvar notification, a channel message, another thread finishing.
    ///
    /// This is the counterpart of [`is_acquire`](TransitionRole::is_acquire),
    /// not a superset of it, and the line between them is what makes two
    /// diagnoses distinguishable. A thread stuck before an acquire waits for a
    /// resource somebody still *holds*, which is a lock-order problem; a thread
    /// stuck before a blocking wait waits for an event that may already have
    /// been lost, or that nobody will ever send. Taking a semaphore permit is
    /// the former even though the operation blocks, so it answers `false` here.
    ///
    /// A channel receive honestly answers `true` to both: it takes a token off a
    /// resource place, which is the mechanism `is_acquire` asks about, and it
    /// waits for a message, which is what this asks about.
    ///
    /// Note this is a narrower question than ConcIR's own `Op::is_blocking`,
    /// which asks whether an operation *can* block at all.
    fn is_blocking_wait(&self) -> bool;
}

impl<PK, TK, AK> Net<PK, TK, AK> {
    /// Whether no arc can ever take a token out of `place`: no input arc and no
    /// reset arc. Read and inhibitor arcs do not count, since neither consumes.
    ///
    /// Purely structural, so it needs no kind. It exists to back up
    /// [`PlaceRole::is_terminal`] where the lowering did not annotate an exit —
    /// a detached thread's last place, or a MIR block P/T never labelled
    /// `FunctionEnd`. It does mean a control place that simply *forgot* its
    /// outgoing arc reads as an ending rather than as a modeling bug, which is
    /// the price of the fallback.
    pub fn is_sink(&self, place: PlaceId) -> bool {
        !self.arcs_at(place).any(|arc| {
            matches!(
                arc.direction,
                ArcDir::Input | ArcDir::Reset | ArcDir::Broadcast { .. }
            )
        })
    }
}

impl<PK: PlaceRole, TK, AK> Net<PK, TK, AK> {
    /// Whether `place` is a shared resource (`false` for an unknown id).
    pub fn is_resource(&self, place: PlaceId) -> bool {
        self.place(place).is_some_and(|p| p.kind.is_resource())
    }

    /// Whether `place` is somewhere a thread legitimately ends — annotated as
    /// such by its kind, or structurally unable to pass a token on
    /// ([`Net::is_sink`]).
    pub fn is_terminal(&self, place: PlaceId) -> bool {
        self.place(place).is_some_and(|p| {
            p.kind.is_terminal()
                || (!p.kind.is_explicit_non_terminal() && self.is_sink(place))
        })
    }

    /// The places whose tokens say a thread is stuck: control-flow places that
    /// are not a thread terminal, evaluated over any [`CountMarkingView`].
    pub fn blocked_places_view<M: CountMarkingView>(&self, marking: &M) -> Vec<PlaceId> {
        marking
            .populated_places()
            .into_iter()
            .filter(|&place| !self.is_resource(place) && !self.is_terminal(place))
            .collect()
    }

    /// The places whose tokens say a thread is stuck: control-flow places that
    /// are not a thread terminal.
    ///
    /// A resource token is not evidence of anything — an unlocked mutex sits on
    /// its own resource place — and a token on a thread end is a thread that
    /// finished.
    pub fn blocked_places<T: PlaceTokens>(&self, marking: &Marking<T>) -> Vec<PlaceId> {
        self.blocked_places_view(marking)
    }

    /// Whether a marking view that has nothing left to fire is a genuine deadlock.
    pub fn is_deadlock_view<M: CountMarkingView>(&self, marking: &M) -> bool {
        marking
            .populated_places()
            .into_iter()
            .any(|place| !self.is_resource(place) && !self.is_terminal(place))
    }

    /// Whether a marking that has nothing left to fire is a genuine deadlock.
    ///
    /// Being blocked is not enough: a run where every thread reached its end and
    /// gave every lock back also has no enabled transition, and that is a normal
    /// termination.
    pub fn is_deadlock<T: PlaceTokens>(&self, marking: &Marking<T>) -> bool {
        self.is_deadlock_view(marking)
    }
}

impl<PK: PlaceRole, TK: TransitionRole, AK> Net<PK, TK, AK> {
    /// Whether a token on `place` is parked on an *event*: every transition that
    /// could carry it away needs another thread to produce something first.
    ///
    /// This is what turns one blocked place in a counterexample into a specific
    /// diagnosis. A lost notification and a lock-order deadlock are both "a
    /// token that cannot move", but they are different bugs with different
    /// repairs, and the difference is legible here.
    ///
    /// Derived rather than annotated, because both frontends already keep *what
    /// operation this is* on the transition — a place kind saying "wait point"
    /// would be that same fact copied onto the place, free to drift out of step
    /// with the arcs around it. The cost is that a wait construct assembled in
    /// some unforeseen shape reads as an ordinary blocked place: the diagnosis
    /// degrades, it does not turn wrong.
    ///
    /// A resource place is never a wait point (an unlocked mutex resting on its
    /// own place is not waiting for anything), and neither is a place nothing
    /// consumes from — that is a [sink](Net::is_sink), an ending.
    pub fn is_wait_point(&self, place: PlaceId) -> bool {
        if self.place(place).is_none_or(|p| p.kind.is_resource()) {
            return false;
        }
        let mut has_exit = false;
        for arc in self.arcs_at(place) {
            if !matches!(
                arc.direction,
                ArcDir::Input | ArcDir::Reset | ArcDir::Broadcast { .. }
            ) {
                continue;
            }
            has_exit = true;
            if !self
                .transition(arc.transition)
                .is_some_and(|t| t.kind.is_blocking_wait())
            {
                return false;
            }
        }
        has_exit
    }
}
