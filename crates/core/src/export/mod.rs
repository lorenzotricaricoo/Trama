//! Taking the knowledge out as files (#388): a meeting, a note, a project page or a person
//! page as Markdown, and the whole library as a folder of Markdown and JSON files
//! ([`bundle`]) that stays readable without Trama.
//!
//! As the brief does ([`crate::knowledge::brief`]), each file is a typed read model
//! ([`documents`]) and a renderer ([`render`]): the app only chooses where the file goes.
//! The renderers write in the interface language, their headings from the `export`
//! catalog (`locales/<locale>/export.ftl`), and the speaker labels the caller passes
//! ([`Labels`]), so a transcript says "Me" and "Others" as the meeting page does.
//!
//! **What the text is.** Titles, items, quotes and transcript lines are written as
//! literal Markdown on one line ([`crate::knowledge::brief::plain_markdown`]): a link, an
//! image or HTML a model wrote stays text, never a link that hides where it points. The
//! summary keeps its lists and emphasis, but not its links nor its HTML
//! ([`render::safe_block`]). A note's text is the user's own and is written as it is.
//! The only links in a file are the ones the export writes itself, between the files of
//! a bundle.
//!
//! **Deterministic.** The same library gives the same files: a fixed order, `\n` line
//! ends, dates as `YYYY-MM-DD` (and `HH:MM` for when a meeting started) in the time zone
//! the [`Format`] is given, no path of the machine and no ids in the Markdown.
//!
//! **What is left out**, as on the pages: sources in the trash, the quotes from them,
//! removed items, people and projects.

pub mod bundle;
pub mod documents;
pub mod names;
pub mod render;

use fluent_bundle::FluentArgs;

use crate::curator::job::local_utc_offset_minutes;
use crate::i18n::{Catalog, I18nError, Localizer};
use crate::storage::{Timestamp, date_of};

pub use bundle::{ExportCounts, ExportError, ExportProgress, ExportReport, export_library};
pub use documents::{PersonDoc, ProjectDoc, SourceDoc, person_doc, project_doc, source_doc};
pub use render::{
    Links, person_stem, project_stem, render_person, render_project, render_source, source_stem,
};

/// The headings of the files, one catalog per supported locale.
pub const CATALOGS: &[Catalog] = &[
    Catalog {
        locale: "en",
        name: "export",
        source: include_str!("../../../../locales/en/export.ftl"),
    },
    Catalog {
        locale: "it",
        name: "export",
        source: include_str!("../../../../locales/it/export.ftl"),
    },
];

/// How a transcript names who spoke, as the meeting page does: the caller passes its own
/// labels, translated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Labels {
    /// The microphone track: the user.
    pub me: String,
    /// The system audio: the other participants.
    pub others: String,
    /// A note the user typed while recording.
    pub note: String,
}

/// The language, the speaker labels and the time zone the files are written in.
#[derive(Debug)]
pub struct Format {
    l10n: Localizer,
    labels: Labels,
    utc_offset_minutes: fn(Timestamp) -> i32,
}

impl Format {
    /// Files in `locale` (a BCP 47 tag; English when it is not supported), their dates in
    /// this computer's time zone.
    pub fn new(locale: &str, labels: Labels) -> Result<Self, I18nError> {
        Self::with_offset(locale, labels, local_utc_offset_minutes)
    }

    /// As [`Format::new`], the dates in the time zone `utc_offset_minutes` gives for a
    /// time (a test gives a fixed one).
    pub fn with_offset(
        locale: &str,
        labels: Labels,
        utc_offset_minutes: fn(Timestamp) -> i32,
    ) -> Result<Self, I18nError> {
        Ok(Self {
            l10n: Localizer::new(&[locale], CATALOGS)?,
            labels,
            utc_offset_minutes,
        })
    }

    /// The negotiated locale, `en` or `it`.
    pub fn locale(&self) -> String {
        self.l10n.locale().to_string()
    }

    pub(crate) fn labels(&self) -> &Labels {
        &self.labels
    }

    /// A message of the catalog.
    pub(crate) fn t(&self, id: &str) -> String {
        self.l10n.message(id, None)
    }

    /// A message of the catalog with one argument.
    pub(crate) fn t1(&self, id: &str, name: &'static str, value: &str) -> String {
        let mut args = FluentArgs::new();
        args.set(name, value.to_owned());
        self.l10n.message(id, Some(&args))
    }

    /// `2027-01-15`, in the format's time zone.
    pub fn day(&self, at: Timestamp) -> String {
        date_of(at, (self.utc_offset_minutes)(at))
    }

    /// `2027-01-15 10:04`, in the format's time zone.
    pub fn moment(&self, at: Timestamp) -> String {
        let local = at.saturating_add(i64::from((self.utc_offset_minutes)(at)) * 60_000);
        let minutes = local.div_euclid(60_000).rem_euclid(24 * 60);
        format!("{} {:02}:{:02}", self.day(at), minutes / 60, minutes % 60)
    }
}
