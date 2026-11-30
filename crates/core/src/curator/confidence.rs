//! Whether an item is **confident** (ADR 0010, "What the confidence is for"): the one rule
//! the pages and the lists read, so that the interface compares no numbers.
//!
//! An item is confident when the user wrote it or edited it ([`ItemOrigin::by_user`]), or
//! when the curator recorded it with a confidence at or above the review threshold of the
//! model of that run ([`thresholds::review_threshold`], for the item's kind). The others
//! are **less certain**: the page writer may say them only as something that was
//! mentioned, and the lists fold them under the confident ones.
//!
//! - An accepted doubt counts as the user's: answering it applied the item as a change of
//!   the user's. An undone edit no longer counts, so undoing it makes the item less
//!   certain again.
//! - Moving an item to a project, merging it or removing it, and a note to the curator
//!   about it, say nothing of whether it is right: they leave it as it was.
//! - The model is the one kept on the creating change (`change.model`), so purging the
//!   source, which removes the run, does not change the answer. A model that is unknown
//!   (or was lost to a purge before 0.2.3) gets the uncalibrated threshold.
//! - An item the curator recorded without a confidence counts as confident: there is no
//!   number to doubt it by. The curator records every item with one; only items made by
//!   hand through the change API, in tests, have none.

use super::thresholds::{ReviewKind, applies_on_its_own};
use crate::storage::{Item, ItemKind, ItemOrigin, Library, Result};

/// Whether an item of `kind` with this origin is confident.
pub fn is_confident(origin: &ItemOrigin, kind: ItemKind) -> bool {
    origin.by_user
        || origin.curator.as_ref().is_none_or(|(confidence, model)| {
            applies_on_its_own(model, ReviewKind::Item(kind), *confidence)
        })
}

/// Whether `item` is confident, as read from the library.
pub fn item_is_confident(library: &Library, item: &Item) -> Result<bool> {
    Ok(is_confident(&library.item_origin(item.id)?, item.kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curator(confidence: f64, model: &str) -> ItemOrigin {
        ItemOrigin {
            by_user: false,
            curator: Some((confidence, model.to_owned())),
        }
    }

    #[test]
    fn the_threshold_of_the_model_decides_unless_the_user_vouches_for_it() {
        let kind = ItemKind::Action;
        assert!(is_confident(&curator(0.8, "claude-haiku-5-5"), kind));
        assert!(is_confident(&curator(0.8, "claude-haiku-5-5*"), kind));
        assert!(!is_confident(&curator(0.79, "claude-haiku-5-5"), kind));
        // A model that was not calibrated has the conservative threshold.
        assert!(!is_confident(&curator(0.85, "gpt-6-luna"), kind));
        assert!(is_confident(&curator(0.9, "gpt-6-luna"), kind));
        assert!(!is_confident(&curator(0.85, ""), kind));
        let mut edited = curator(0.3, "claude-haiku-5-5");
        edited.by_user = true;
        assert!(is_confident(&edited, kind));
        assert!(is_confident(
            &ItemOrigin {
                by_user: false,
                curator: None
            },
            kind
        ));
    }
}
