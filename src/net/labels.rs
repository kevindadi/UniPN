//! Generic node labels and labeling traits.
//!
//! [`NodeLabel`] describes a label type that distinguishes silent/unlabeled
//! entries from observable ones and renders a human-readable string for
//! external format codecs. [`Labeled`] exposes a node's canonical label
//! reference so label-level analyses in [`analysis::labels`](crate::analysis::labels)
//! work uniformly across any [`NetSchema`].

use std::borrow::Cow;

use crate::net::{NetSchema, Place, Transition};

/// Domain-generic label carried by a place or transition.
///
/// The default label type in [`UniversalModel`](crate::universal::UniversalModel)
/// is [`String`], while custom [`NetSchema`] instantiations can store arbitrary
/// strongly-typed enums or structs.
pub trait NodeLabel {
    /// Returns `true` when this label represents an unlabeled place or a silent
    /// (`tau`) transition.
    fn is_silent(&self) -> bool;

    /// Human-readable text used by external format codecs (PNML, Tina, LoLA, ...).
    fn display_label(&self) -> Cow<'_, str>;
}

impl NodeLabel for String {
    fn is_silent(&self) -> bool {
        self.is_empty()
    }

    fn display_label(&self) -> Cow<'_, str> {
        Cow::Borrowed(self.as_str())
    }
}

impl NodeLabel for str {
    fn is_silent(&self) -> bool {
        self.is_empty()
    }

    fn display_label(&self) -> Cow<'_, str> {
        Cow::Borrowed(self)
    }
}

impl NodeLabel for &str {
    fn is_silent(&self) -> bool {
        self.is_empty()
    }

    fn display_label(&self) -> Cow<'_, str> {
        Cow::Borrowed(self)
    }
}

impl NodeLabel for () {
    fn is_silent(&self) -> bool {
        true
    }

    fn display_label(&self) -> Cow<'_, str> {
        Cow::Borrowed("")
    }
}

impl<T: NodeLabel> NodeLabel for Option<T> {
    fn is_silent(&self) -> bool {
        self.as_ref().is_none_or(NodeLabel::is_silent)
    }

    fn display_label(&self) -> Cow<'_, str> {
        match self {
            Some(inner) => inner.display_label(),
            None => Cow::Borrowed(""),
        }
    }
}

/// A node or payload exposing its canonical classification label.
pub trait Labeled {
    type Label;

    /// Borrow the label this node carries.
    fn label(&self) -> &Self::Label;
}

impl Labeled for String {
    type Label = String;

    fn label(&self) -> &String {
        self
    }
}

impl<S: NetSchema> Labeled for Place<S> {
    type Label = S::PlaceLabel;

    fn label(&self) -> &S::PlaceLabel {
        &self.label
    }
}

impl<S: NetSchema> Labeled for Transition<S> {
    type Label = S::TransitionLabel;

    fn label(&self) -> &S::TransitionLabel {
        &self.label
    }
}

/// The canonical labeling as a labeling function: exactly one label per node.
///
/// Pass it where an analysis expects a labeling function:
/// `partition_places(&net, canonical)`.
pub fn canonical<N: Labeled>(node: &N) -> Option<N::Label>
where
    N::Label: Clone,
{
    Some(node.label().clone())
}
