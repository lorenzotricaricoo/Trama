//! Small helpers shared across the library.

use crate::storage::{RecordingNote, Segment};

/// A value with a `text` that can be trimmed and checked for emptiness.
///
/// The single source of the "non-empty trimmed text" filter used by the curator and the
/// summary: an item kept when `text.trim()` is not empty.
pub trait HasText {
    /// The item's text.
    fn text(&self) -> &str;
}

impl HasText for Segment {
    fn text(&self) -> &str {
        &self.text
    }
}

impl HasText for RecordingNote {
    fn text(&self) -> &str {
        &self.text
    }
}

impl<T: HasText + ?Sized> HasText for &T {
    fn text(&self) -> &str {
        (**self).text()
    }
}

/// Keeps only the items whose text is non-empty after trimming.
pub trait NonEmptyText: Iterator {
    /// Filters to the items whose [`HasText::text`] is not empty once trimmed.
    fn non_empty_text(self) -> impl Iterator<Item = Self::Item>
    where
        Self: Sized,
        Self::Item: HasText,
    {
        self.filter(|item| !item.text().trim().is_empty())
    }
}

impl<I: Iterator> NonEmptyText for I {}
