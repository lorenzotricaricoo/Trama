//! The small rules the screens show as payload fields (#230, FE-05): the chip of a
//! history row and the fields it lists, why a source can't go to the trash, whether a
//! meeting can be transcribed again, and the name of a note. Moved from the frontend, with
//! its tests.

use trama_core::knowledge::views::history::{HistoryField, shown_fields, tag};
use trama_core::knowledge::views::{can_retranscribe, note_name, trash_blocked};
use trama_core::storage::{MeetingStatus, Operation, TargetKind};

fn field(key: &'static str, after: Option<&str>) -> HistoryField {
    HistoryField {
        key,
        before: None,
        after: after.map(str::to_owned),
    }
}

#[test]
fn every_change_has_its_chip() {
    use Operation::*;
    use TargetKind::*;
    let none: &[HistoryField] = &[];
    let renamed = [field("name", Some("Atlas"))];
    let restyled = [field("name", Some("Atlas")), field("icon", Some("globe"))];
    let reopened = [field("state", Some("open")), field("closedBy", None)];
    let done = [field("state", Some("done"))];
    let cases: &[(Operation, TargetKind, &[HistoryField], &str)] = &[
        (Note, CuratorNote, none, "note"),
        (Update, CuratorNote, none, "note-edited"),
        (Remove, CuratorNote, none, "note-removed"),
        (Assign, Assignment, none, "assigned"),
        (Unassign, Assignment, none, "unassigned"),
        (Remove, Assignment, none, "unassigned"),
        (Create, Project, none, "project-created"),
        (Merge, Project, none, "merged"),
        (Remove, Project, none, "removed"),
        (Update, Project, &renamed, "project-renamed"),
        (Update, Project, &restyled, "project-changed"),
        (Create, Person, none, "person-added"),
        (Merge, Person, none, "merged"),
        (Remove, Person, none, "removed"),
        (Update, Person, &renamed, "person-changed"),
        (Create, Item, none, "added"),
        (Close, Item, &done, "closed"),
        (Merge, Item, none, "merged"),
        (Remove, Item, none, "removed"),
        (Update, Item, &reopened, "reopened"),
        (Update, Item, &done, "updated"),
    ];
    for (operation, kind, fields, expected) in cases {
        assert_eq!(
            tag(*operation, *kind, fields),
            *expected,
            "{operation:?} {kind:?}"
        );
    }
}

#[test]
fn a_row_lists_the_fields_its_chip_does_not_say() {
    let fields = [
        field("text", Some("New")),
        field("state", Some("done")),
        field("closedBy", Some("user")),
    ];
    assert_eq!(shown_fields(Operation::Update, &fields), ["text", "state"]);
    assert!(shown_fields(Operation::Close, &fields).is_empty());
    let reopened = [field("state", Some("open")), field("text", Some("New"))];
    assert!(shown_fields(Operation::Update, &reopened).is_empty());
}

#[test]
fn a_busy_meeting_cannot_go_to_the_trash() {
    assert_eq!(
        trash_blocked(Some(MeetingStatus::Recording)),
        Some("recording")
    );
    assert_eq!(
        trash_blocked(Some(MeetingStatus::Processing)),
        Some("transcribing")
    );
    assert_eq!(trash_blocked(Some(MeetingStatus::Ready)), None);
    assert_eq!(trash_blocked(Some(MeetingStatus::Failed)), None);
    assert_eq!(trash_blocked(None), None);
}

#[test]
fn a_meeting_is_transcribed_again_only_from_audio_on_disk() {
    assert!(can_retranscribe(Some("model_failed"), false, true));
    assert!(can_retranscribe(None, false, true));
    assert!(!can_retranscribe(Some("audio_missing"), false, true));
    assert!(!can_retranscribe(None, true, true));
    assert!(!can_retranscribe(None, false, false));
}

#[test]
fn a_note_is_named_like_the_lists_do() {
    assert_eq!(note_name("Plan", "# Ignored").as_deref(), Some("Plan"));
    assert_eq!(note_name("  Plan ", "").as_deref(), Some("Plan"));
    assert_eq!(
        note_name("", "\n## Launch ideas\nmore").as_deref(),
        Some("Launch ideas")
    );
    assert_eq!(
        note_name("", "> - [ ] call back").as_deref(),
        Some("[ ] call back")
    );
    // Not shortened, unlike the preview of a list row.
    let long = "word ".repeat(60);
    assert_eq!(note_name("", &long).as_deref(), Some(long.trim()));
    assert_eq!(note_name(" ", ""), None);
    assert_eq!(note_name("", "\n  \n# \n"), None);
}
