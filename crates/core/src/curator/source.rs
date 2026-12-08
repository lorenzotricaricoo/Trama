//! The text of a source as the curator sends it, and where each line comes from.
//!
//! A meeting is written like the sources of the evaluation set (`evals/curator/`): a
//! header, then one line per transcript segment, `[HH:MM:SS] Io: text` for the user's
//! microphone and `[HH:MM:SS] Altri: text` for everybody else, with the notes taken
//! while recording among them (`[HH:MM:SS] Appunto di Io: text`). The track names are the
//! ones the `curator-v1` prompts explain. A note is its text as it is.
//!
//! Every line remembers what it was written from (a segment, a recording note or a
//! stretch of the note's text), so an evidence quote found in the text can be mapped back
//! to it ([`super::evidence`]).

use super::labels;
use super::prompt::one_line;
use crate::storage::{
    DAY_MS, Id, Library, RecordingNote, Role, Segment, SourceKind, StorageError, Timestamp,
    VersionOrigin, date_of,
};
use crate::summary::prompt::format_time;
use crate::util::NonEmptyText;

/// What kind of source it is, as the prompts name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceType {
    Meeting,
    Note,
    Document,
}

impl SourceType {
    /// The name in the prompts.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Meeting => "meeting",
            Self::Note => "note",
            Self::Document => "document",
        }
    }

    /// The type named `name` in the evaluation set.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "meeting" => Some(Self::Meeting),
            "note" => Some(Self::Note),
            "document" => Some(Self::Document),
            _ => None,
        }
    }
}

/// What a line of the text was written from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A header written by the curator: not quotable.
    Header,
    /// A transcript segment.
    Segment(i64),
    /// A note taken while recording.
    RecordingNote(Id),
    /// Text of the version's body, starting at this character of the body.
    Body(usize),
}

/// One line of the text, without its newline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub text: String,
    pub origin: Origin,
    /// Characters of the whole text before this line.
    pub start: usize,
    /// Characters at its start repeated from the line it was cut from (the
    /// `[HH:MM:SS] Speaker: ` prefix of the second piece of a halved segment): a quote
    /// that starts in them is placed just after them.
    pub repeated: usize,
}

/// The user's names, as the curator's requests say them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserName {
    pub name: String,
    /// A short name, a nickname or another spelling.
    pub aliases: Vec<String>,
}

impl UserName {
    /// The user of a library; `None` while they have no name.
    pub fn of(library: &Library) -> Result<Option<Self>, StorageError> {
        let me = library.me()?;
        let name = me.name.trim();
        if name.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self {
            name: name.to_owned(),
            aliases: me
                .aliases
                .iter()
                .map(|alias| alias.trim().to_owned())
                .filter(|alias| !alias.is_empty())
                .collect(),
        }))
    }
}

/// A source ready for the curator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceText {
    pub source_type: SourceType,
    /// The date of the source, `YYYY-MM-DD`.
    pub date: String,
    /// The language items are written in (BCP 47), the source's own.
    pub language: String,
    /// The version the text was read from; `None` for a text from outside the library
    /// (the evaluation set).
    pub version_id: Option<Id>,
    /// Who the user ("Io") is: the name and other names of the person with `is_me`, so the
    /// model knows them when someone names them. `None` until the user gives a name, and
    /// for a text from outside the library.
    pub user: Option<UserName>,
    pub(crate) lines: Vec<Line>,
}

/// Why a source can't be curated.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// The source has no version yet, or a meeting no transcription.
    #[error("source {0} has nothing to curate yet")]
    NoText(Id),
    /// The source has no words.
    #[error("source {0} is empty")]
    Empty(Id),
}

impl SourceText {
    /// A text from outside the library, laid out like the evaluation set: for a meeting,
    /// lines that start with `[HH:MM:SS]` are segments (numbered from 1) and the lines
    /// before the first one are its header; for a note or a document every line is text
    /// of the body. The text is trimmed, as the evaluation does.
    pub fn from_text(source_type: SourceType, date: &str, language: &str, text: &str) -> Self {
        let text = text.trim();
        let mut lines = Vec::new();
        let mut start = 0;
        let mut seen_segment = false;
        let mut seq = 0;
        for line in text.split('\n') {
            let origin = match source_type {
                SourceType::Meeting if is_timed(line) => {
                    seen_segment = true;
                    seq += 1;
                    Origin::Segment(seq)
                }
                SourceType::Meeting if !seen_segment => Origin::Header,
                _ => Origin::Body(start),
            };
            lines.push(Line {
                text: line.to_owned(),
                origin,
                start,
                repeated: 0,
            });
            start += line.chars().count() + 1;
        }
        Self {
            source_type,
            date: date.to_owned(),
            language: language.to_owned(),
            version_id: None,
            user: None,
            lines,
        }
    }

    /// The current version of a source in the library. `utc_offset_minutes` is the
    /// offset of the user's time zone, for the date and time in the header.
    ///
    /// The language is the source's, else the meeting language of Settings, as for the
    /// summary.
    pub fn from_library(
        library: &Library,
        source_id: Id,
        utc_offset_minutes: i32,
    ) -> Result<Self, SourceError> {
        let source = library.source(source_id)?;
        let version = library
            .current_version(source_id)?
            .ok_or(SourceError::NoText(source_id))?;
        let language = match source.language.filter(|tag| !tag.trim().is_empty()) {
            Some(tag) => tag,
            None => library.meeting_language()?,
        };
        let local = source.occurred_at + i64::from(utc_offset_minutes) * 60_000;
        let (date, time) = date_time(local);
        let mut text = match source.kind {
            SourceKind::Meeting => {
                if version.origin != VersionOrigin::Transcription {
                    return Err(SourceError::NoText(source_id));
                }
                let segments = library.segments(version.id)?;
                let notes = library.recording_notes(source_id)?;
                let duration = library.meeting(source_id)?.duration_ms;
                Self::meeting(&date, &time, duration, &language, &segments, &notes)
            }
            SourceKind::Note => Self::note_body(
                SourceType::Note,
                &date,
                &language,
                version.body.as_deref().unwrap_or(""),
            ),
            // A document is read as a note is, line by line with character offsets; the
            // prompts are told it is a document (#433).
            SourceKind::Document => Self::note_body(
                SourceType::Document,
                &date,
                &language,
                version.body.as_deref().unwrap_or(""),
            ),
        };
        if !text
            .lines
            .iter()
            .any(|l| l.origin != Origin::Header && l.text.chars().any(char::is_alphanumeric))
        {
            return Err(SourceError::Empty(source_id));
        }
        text.version_id = Some(version.id);
        text.user = UserName::of(library)?;
        Ok(text)
    }

    /// A note's or a document's body, line by line, with offsets in characters of the
    /// body. It is not trimmed, so the offsets are those of the stored version.
    fn note_body(source_type: SourceType, date: &str, language: &str, body: &str) -> Self {
        let mut lines = Vec::new();
        let mut start = 0;
        for line in body.split('\n') {
            lines.push(Line {
                text: line.to_owned(),
                origin: Origin::Body(start),
                start,
                repeated: 0,
            });
            start += line.chars().count() + 1;
        }
        Self {
            source_type,
            date: date.to_owned(),
            language: language.to_owned(),
            version_id: None,
            user: None,
            lines,
        }
    }

    /// A meeting: header, then segments and recording notes in time order.
    pub(crate) fn meeting(
        date: &str,
        time: &str,
        duration_ms: Option<i64>,
        language: &str,
        segments: &[Segment],
        notes: &[RecordingNote],
    ) -> Self {
        let minutes = duration_ms
            .or_else(|| segments.iter().map(|s| s.end_ms).max())
            .map_or(0, |ms| (ms + 59_999) / 60_000);
        let mut header = vec![
            format!("Meeting · {date} {time} · {minutes} min"),
            labels::TRACKS_LINE.to_owned(),
        ];
        let notes: Vec<&RecordingNote> = notes.iter().non_empty_text().collect();
        if !notes.is_empty() {
            header.push(labels::NOTES_LINE.to_owned());
        }
        header.push(String::new());

        // Segments and notes by time; at the same time the segment comes first.
        let mut body: Vec<(i64, u8, String, Origin)> = segments
            .iter()
            .non_empty_text()
            .map(|s| {
                let speaker = match s.role {
                    Role::Me => labels::ME,
                    Role::Others => labels::OTHERS,
                };
                let text = one_line(&s.text);
                (
                    s.start_ms,
                    0,
                    format!("[{}] {speaker}: {text}", format_time(s.start_ms)),
                    Origin::Segment(s.id),
                )
            })
            .collect();
        body.extend(notes.iter().map(|n| {
            (
                n.at_ms,
                1,
                format!(
                    "[{}] {}: {}",
                    format_time(n.at_ms),
                    labels::NOTE_SPEAKER,
                    one_line(&n.text)
                ),
                Origin::RecordingNote(n.id),
            )
        }));
        body.sort_by_key(|(at, order, _, _)| (*at, *order));

        let mut lines = Vec::new();
        let mut start = 0;
        let all = header
            .into_iter()
            .map(|text| (text, Origin::Header))
            .chain(body.into_iter().map(|(_, _, text, origin)| (text, origin)));
        for (text, origin) in all {
            let len = text.chars().count();
            lines.push(Line {
                text,
                origin,
                start,
                repeated: 0,
            });
            start += len + 1;
        }
        Self {
            source_type: SourceType::Meeting,
            date: date.to_owned(),
            language: language.to_owned(),
            version_id: None,
            user: None,
            lines,
        }
    }

    /// The whole text, as sent when it fits one request.
    pub fn text(&self) -> String {
        join(&self.lines)
    }

    /// The header lines at the start (a meeting's), repeated in every part of a long
    /// source.
    pub(crate) fn header(&self) -> &[Line] {
        let count = self
            .lines
            .iter()
            .take_while(|l| l.origin == Origin::Header)
            .count();
        &self.lines[..count]
    }
}

/// Lines joined by newlines.
pub(crate) fn join(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether a line starts with a `[HH:MM:SS]` time.
fn is_timed(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.len() >= 10
        && bytes[0] == b'['
        && bytes[9] == b']'
        && bytes[1..9].iter().enumerate().all(|(i, b)| {
            if i == 2 || i == 5 {
                *b == b':'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// Date (`YYYY-MM-DD`) and time (`HH:MM`) of a timestamp already moved to local time.
fn date_time(local: Timestamp) -> (String, String) {
    let minutes = local.rem_euclid(DAY_MS) / 60_000;
    (
        date_of(local, 0),
        format!("{:02}:{:02}", minutes / 60, minutes % 60),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(id: i64, role: Role, start_ms: i64, text: &str) -> Segment {
        Segment {
            id,
            version_id: Id::nil(),
            seq: u32::try_from(id).unwrap(),
            role,
            start_ms,
            end_ms: start_ms + 4_000,
            text: text.into(),
        }
    }

    #[test]
    fn meetings_are_written_like_the_evaluation_set() {
        let note = RecordingNote {
            id: Id::nil(),
            meeting_id: Id::nil(),
            at_ms: 7_000,
            text: "chiedere il preventivo".into(),
            created_at: 0,
            updated_at: 0,
        };
        let text = SourceText::meeting(
            "2026-09-21",
            "14:00",
            Some(95_000),
            "it",
            &[
                segment(10, Role::Me, 2_000, "Ciao  Elena,\nciao Marco."),
                segment(11, Role::Others, 7_000, "Fatta, l'ho mandata giovedì."),
                segment(12, Role::Others, 9_000, "   "),
            ],
            &[note],
        );
        assert_eq!(
            text.text(),
            "Meeting · 2026-09-21 14:00 · 2 min\n\
             Tracce: Io (microfono) · Altri (audio di sistema, tutti gli altri partecipanti)\n\
             Appunti: le righe \"Appunto di Io\" sono note scritte da Io durante la registrazione\n\
             \n\
             [00:00:02] Io: Ciao Elena, ciao Marco.\n\
             [00:00:07] Altri: Fatta, l'ho mandata giovedì.\n\
             [00:00:07] Appunto di Io: chiedere il preventivo"
        );
        assert_eq!(text.header().len(), 4);
        let origins: Vec<Origin> = text.lines[4..].iter().map(|l| l.origin).collect();
        assert_eq!(
            origins,
            [
                Origin::Segment(10),
                Origin::Segment(11),
                Origin::RecordingNote(Id::nil())
            ]
        );
        // Line starts count characters, not bytes.
        let last = &text.lines[6];
        assert_eq!(
            text.text().chars().skip(last.start).collect::<String>(),
            last.text
        );
    }

    #[test]
    fn evaluation_texts_keep_their_layout() {
        let raw = "\nMeeting · 2026-09-21 14:00 · 2 min\nTracce: x\n\n[00:00:02] Io: Ciao.\n\
                   [00:00:07] Altri: Fatta.\nriga libera\n";
        let text = SourceText::from_text(SourceType::Meeting, "2026-09-21", "it", raw);
        assert_eq!(text.text(), raw.trim());
        assert_eq!(text.header().len(), 3);
        assert_eq!(text.lines[3].origin, Origin::Segment(1));
        assert_eq!(text.lines[4].origin, Origin::Segment(2));
        assert!(matches!(text.lines[5].origin, Origin::Body(_)));

        let note = SourceText::from_text(SourceType::Note, "2026-09-15", "it", "a\nbè\nc");
        let starts: Vec<Origin> = note.lines.iter().map(|l| l.origin).collect();
        assert_eq!(starts, [Origin::Body(0), Origin::Body(2), Origin::Body(5)]);
        assert!(note.header().is_empty());
    }

    #[test]
    fn dates_follow_the_time_zone() {
        // 2027-01-15 23:30 UTC.
        let at = 1_800_055_800_000;
        assert_eq!(date_time(at).0, "2027-01-15");
        assert_eq!(date_time(at + 60 * 60_000).0, "2027-01-16");
        assert_eq!(date_time(at).1, "23:30");
    }
}
