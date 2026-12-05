//! The labels that go to the model, in one place.
//!
//! They are Italian whatever the language of the source: the track names of a meeting
//! ("Io", "Altri"), the lines of its header and the owner of an action that is the user.
//! The prompts (`prompts/*.txt`) explain them by these names, and the calibration of the
//! curator (ADR 0009) is tied to `PROMPT_VERSION`: changing one byte here changes what the
//! model reads, so it needs a new prompt version and a new measurement. The tests at the
//! bottom pin the whole messages.

/// The user: their microphone track, the owner of their actions, the prompts' "Io".
pub(crate) const ME: &str = "Io";
/// Everybody else, mixed on the system-audio track.
pub(crate) const OTHERS: &str = "Altri";
/// The line of a meeting header that explains the two tracks.
pub(crate) const TRACKS_LINE: &str =
    "Tracce: Io (microfono) · Altri (audio di sistema, tutti gli altri partecipanti)";
/// The line of a meeting header that explains the recording notes.
pub(crate) const NOTES_LINE: &str =
    "Appunti: le righe \"Appunto di Io\" sono note scritte da Io durante la registrazione";
/// The speaker of a note written while recording.
pub(crate) const NOTE_SPEAKER: &str = "Appunto di Io";
/// The owner of an action in the pages' input: the person who reads the page.
pub(crate) const PAGE_USER_OWNER: &str = "(user)";

#[cfg(test)]
mod tests {
    use crate::curator::Owner;
    use crate::curator::prompt::{source_header, source_user};
    use crate::curator::source::{SourceText, SourceType, UserName};
    use crate::storage::{Id, RecordingNote, Role, Segment};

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

    /// The whole user message of a meeting, with the user's name, the way the model gets it.
    #[test]
    fn the_meeting_message_is_pinned() {
        let note = RecordingNote {
            id: Id::nil(),
            meeting_id: Id::nil(),
            at_ms: 7_000,
            text: "chiedere il preventivo".into(),
            created_at: 0,
            updated_at: 0,
        };
        let mut text = SourceText::meeting(
            "2026-09-21",
            "14:00",
            Some(95_000),
            "it",
            &[
                segment(10, Role::Me, 2_000, "Ciao Elena."),
                segment(11, Role::Others, 7_000, "Fatta, l'ho mandata."),
            ],
            &[note],
        );
        text.user = Some(UserName {
            name: "Giulia".into(),
            aliases: vec!["Giuli".into()],
        });
        let header = source_header(&text, Some((1, 2)));
        assert_eq!(
            source_user(&header, &text.text()),
            "SOURCE (type: meeting, date: 2026-09-21, part 1 of 2)\n\
             THE USER (\"Io\"): Giulia (also called: Giuli)\n\
             <source_text>\n\
             Meeting · 2026-09-21 14:00 · 2 min\n\
             Tracce: Io (microfono) · Altri (audio di sistema, tutti gli altri partecipanti)\n\
             Appunti: le righe \"Appunto di Io\" sono note scritte da Io durante la registrazione\n\
             \n\
             [00:00:02] Io: Ciao Elena.\n\
             [00:00:07] Altri: Fatta, l'ho mandata.\n\
             [00:00:07] Appunto di Io: chiedere il preventivo\n\
             </source_text>"
        );
    }

    /// A note is sent as it is: no label at all.
    #[test]
    fn the_note_message_is_pinned() {
        let text = SourceText::from_text(
            SourceType::Note,
            "2026-09-21",
            "it",
            "Chiamare Elena.\nIo preparo il preventivo.",
        );
        let header = source_header(&text, None);
        assert_eq!(
            source_user(&header, &text.text()),
            "SOURCE (type: note, date: 2026-09-21)\n<source_text>\nChiamare Elena.\nIo preparo il preventivo.\n</source_text>"
        );
    }

    /// The owner labels of the actions, sent to the filter, the linker and the page writer.
    #[test]
    fn the_owner_labels_are_pinned() {
        assert_eq!(Owner::Me.as_prompt(), "Io");
        assert_eq!(Owner::Named("Marco".into()).as_prompt(), "Marco");
        // What the page writer's prompt names (`prompts/page_writing.txt`).
        assert_eq!(super::PAGE_USER_OWNER, "(user)");
    }

    /// FNV-1a, 64 bits: stable across Rust versions, unlike `DefaultHasher`.
    fn fnv(text: &str) -> u64 {
        text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// The whole system prompt of each step for an Italian source (what the calibration
    /// measured), pinned by hash together with `PROMPT_VERSION`: a change to a prompt
    /// file, to a label or to the format hint fails here until the version is bumped and
    /// the hashes are updated on purpose.
    #[test]
    fn the_system_prompts_are_pinned_to_the_prompt_version() {
        use crate::curator::Step;
        use crate::curator::prompt::{PROMPT_VERSION, system};
        let got: Vec<(&str, u64)> = [
            Step::Assignment,
            Step::Extraction,
            Step::Filter,
            Step::Linking,
            Step::Copies,
        ]
        .into_iter()
        .map(|step| (step.as_str(), fnv(&system(step, "it", &[]))))
        .collect();
        assert_eq!(PROMPT_VERSION, "curator-v6");
        assert_eq!(
            got,
            [
                ("assignment", 10742774803023002795),
                ("extraction", 10650865470947894837),
                ("filter", 1913385653406118525),
                ("linking", 10879298021756390334),
                ("copies", 17069816561126922170)
            ]
        );
    }
}
