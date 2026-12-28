//! Type-level schema trait ([`NetSchema`]), built-in zero-sized schemas, and
//! the [`define_net_schema!`](crate::define_net_schema) declarative macro.
//!
//! Each dimension of a Petri-net formalism is an associated type on a
//! [`NetSchema`] marker struct. Unused dimensions default to zero-sized `()`,
//! taking zero bytes per node/arc and optimizing away completely under
//! monomorphization, while allowing arbitrary distinct schemas to coexist in
//! the same binary.

use std::marker::PhantomData;

use super::capabilities::BoundedCapacity;
use super::time::Interval;
use super::token::PlaceTokens;

/// Type-level bundle describing every extensible dimension of a [`Net`](crate::net::Net).
///
/// Unused dimensions should be set to `()` so they occupy zero bytes.
pub trait NetSchema {
    /// Per-place token slot stored in [`Marking`](crate::net::Marking).
    type Token: PlaceTokens;

    /// Classification/label carried by each place.
    type PlaceLabel;
    /// Capacity bound and overflow policy carried by each place.
    type Capacity;
    /// Extra domain-specific place payload.
    type PlaceExt;

    /// Classification/label carried by each transition.
    type TransitionLabel;
    /// Static preemption priority carried by each transition.
    type Priority;
    /// Timing / delay specification carried by each transition.
    type Timing;
    /// Guard predicate carried by each transition.
    type Guard;
    /// State updater carried by each transition.
    type Update;
    /// Extra domain-specific transition payload.
    type TransitionExt;

    /// Timing constraint carried by each arc.
    type ArcTiming;
    /// Color / data inscription carried by each arc.
    type ArcInscription;
    /// Extra domain-specific arc payload.
    type ArcExt;
}

/// Pure Place/Transition schema: `Token = usize` and every optional attribute is `()`.
pub struct PtSchema;

impl NetSchema for PtSchema {
    type Token = usize;

    type PlaceLabel = ();
    type Capacity = ();
    type PlaceExt = ();

    type TransitionLabel = ();
    type Priority = ();
    type Timing = ();
    type Guard = ();
    type Update = ();
    type TransitionExt = ();

    type ArcTiming = ();
    type ArcInscription = ();
    type ArcExt = ();
}

/// Labeled discrete Petri-net schema with optional capacities and custom extensions.
#[allow(clippy::type_complexity)]
pub struct LabeledSchema<PL, TL, Cap = (), PE = (), TE = (), AE = ()>(
    PhantomData<fn() -> (PL, TL, Cap, PE, TE, AE)>,
);

impl<PL, TL, Cap, PE, TE, AE> NetSchema for LabeledSchema<PL, TL, Cap, PE, TE, AE> {
    type Token = usize;

    type PlaceLabel = PL;
    type Capacity = Cap;
    type PlaceExt = PE;

    type TransitionLabel = TL;
    type Priority = ();
    type Timing = ();
    type Guard = ();
    type Update = ();
    type TransitionExt = TE;

    type ArcTiming = ();
    type ArcInscription = ();
    type ArcExt = AE;
}

/// Priority Time Petri-net schema with configurable timing, priority, capacity,
/// labels, and custom extensions.
#[allow(clippy::type_complexity)]
pub struct PriorityTimedSchema<
    TM = Interval<u64>,
    PR = i32,
    Cap = BoundedCapacity,
    PL = (),
    TL = (),
    PE = (),
    TE = (),
    AE = (),
>(PhantomData<fn() -> (TM, PR, Cap, PL, TL, PE, TE, AE)>);

impl<TM, PR, Cap, PL, TL, PE, TE, AE> NetSchema
    for PriorityTimedSchema<TM, PR, Cap, PL, TL, PE, TE, AE>
{
    type Token = usize;

    type PlaceLabel = PL;
    type Capacity = Cap;
    type PlaceExt = PE;

    type TransitionLabel = TL;
    type Priority = PR;
    type Timing = TM;
    type Guard = ();
    type Update = ();
    type TransitionExt = TE;

    type ArcTiming = ();
    type ArcInscription = ();
    type ArcExt = AE;
}

/// Guarded Petri-net schema with custom guard predicate, state updater, token
/// container, optional labels, capacity, and extensions.
#[allow(clippy::type_complexity)]
pub struct GuardedSchema<G, U = (), PL = (), TL = (), Cap = (), T = usize, PE = (), TE = (), AE = ()>(
    PhantomData<fn() -> (G, U, PL, TL, Cap, T, PE, TE, AE)>,
);

impl<G, U, PL, TL, Cap, T: PlaceTokens, PE, TE, AE> NetSchema
    for GuardedSchema<G, U, PL, TL, Cap, T, PE, TE, AE>
{
    type Token = T;

    type PlaceLabel = PL;
    type Capacity = Cap;
    type PlaceExt = PE;

    type TransitionLabel = TL;
    type Priority = ();
    type Timing = ();
    type Guard = G;
    type Update = U;
    type TransitionExt = TE;

    type ArcTiming = ();
    type ArcInscription = ();
    type ArcExt = AE;
}

/// Declare a custom zero-sized [`NetSchema`] marker struct, overriding only
/// the desired associated types in any order (unspecified types default to
/// `Token = usize` and `()` everywhere else).
///
/// # Example
///
/// ```rust
/// use unipn::{BoundedCapacity, Interval, define_net_schema};
///
/// define_net_schema! {
///     pub struct MyPtpnSchema {
///         Capacity = BoundedCapacity,
///         Priority = i32,
///         Timing = Interval<u64>,
///     }
/// }
/// ```
#[macro_export]
macro_rules! define_net_schema {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident {
            $($field:ident = $ty:ty),* $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis struct $name;

        $crate::define_net_schema!(@impl $name,
            [
                Token = usize,
                PlaceLabel = (),
                Capacity = (),
                PlaceExt = (),
                TransitionLabel = (),
                Priority = (),
                Timing = (),
                Guard = (),
                Update = (),
                TransitionExt = (),
                ArcTiming = (),
                ArcInscription = (),
                ArcExt = (),
            ];
            $($field = $ty,)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
    ) => {
        impl $crate::net::NetSchema for $name {
            type Token = $tok;
            type PlaceLabel = $pl;
            type Capacity = $cap;
            type PlaceExt = $pe;
            type TransitionLabel = $tl;
            type Priority = $pr;
            type Timing = $tm;
            type Guard = $g;
            type Update = $u;
            type TransitionExt = $te;
            type ArcTiming = $at;
            type ArcInscription = $ai;
            type ArcExt = $ae;
        }
    };

    (@impl $name:ident,
        [
            Token = $_old:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        Token = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $new,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $_old:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        PlaceLabel = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $new,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $_old:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        Capacity = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $new,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $_old:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        PlaceExt = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $new,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $_old:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        TransitionLabel = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $new,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $_old:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        Priority = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $new,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $_old:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        Timing = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $new,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $_old:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        Guard = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $new,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $_old:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        Update = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $new,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $_old:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        TransitionExt = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $new,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $_old:ty,
            ArcInscription = $ai:ty,
            ArcExt = $ae:ty,
        ];
        ArcTiming = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $new,
                ArcInscription = $ai,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $_old:ty,
            ArcExt = $ae:ty,
        ];
        ArcInscription = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $new,
                ArcExt = $ae,
            ];
            $($rest)*
        );
    };

    (@impl $name:ident,
        [
            Token = $tok:ty,
            PlaceLabel = $pl:ty,
            Capacity = $cap:ty,
            PlaceExt = $pe:ty,
            TransitionLabel = $tl:ty,
            Priority = $pr:ty,
            Timing = $tm:ty,
            Guard = $g:ty,
            Update = $u:ty,
            TransitionExt = $te:ty,
            ArcTiming = $at:ty,
            ArcInscription = $ai:ty,
            ArcExt = $_old:ty,
        ];
        ArcExt = $new:ty, $($rest:tt)*
    ) => {
        $crate::define_net_schema!(@impl $name,
            [
                Token = $tok,
                PlaceLabel = $pl,
                Capacity = $cap,
                PlaceExt = $pe,
                TransitionLabel = $tl,
                Priority = $pr,
                Timing = $tm,
                Guard = $g,
                Update = $u,
                TransitionExt = $te,
                ArcTiming = $at,
                ArcInscription = $ai,
                ArcExt = $new,
            ];
            $($rest)*
        );
    };
}
