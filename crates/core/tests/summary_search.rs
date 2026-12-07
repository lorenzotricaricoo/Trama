//! Search over summaries (#369): the title, text and key points of the current summary of
//! a source are found, a summary generated again or edited replaces the one before, and a
//! source in the trash or removed is not found. Driven headless through the core API.

mod common;

use common::{DAY, MINUTE, ManualClock, library};
use trama_core::storage::*;

fn segment(start_ms: i64, text: &str) -> NewSegment {
    NewSegment {
        role: Role::Others,
        start_ms,
        end_ms: start_ms + 2_000,
        text: text.to_owned(),
    }
}

fn summary(title: &str, body: &str, key_points: Vec<KeyPoint>) -> NewSummary {
    NewSummary {
        title: title.into(),
        body: body.into(),
        key_points,
        language: "it".into(),
        model: "test-model".into(),
        prompt_version: "1".into(),
    }
}

/// A meeting transcribed with words no summary uses.
fn meeting(library: &mut Library) -> (Id, Id) {
    let meeting = library.create_meeting("it", ManualClock::START).unwrap().id;
    let version = library
        .add_transcription(meeting, "engine", &[segment(0, "Buongiorno a tutti.")])
        .unwrap()
        .id;
    library
        .set_meeting_status(meeting, MeetingStatus::Ready, Some(60_000))
        .unwrap();
    (meeting, version)
}

/// The summary hits of `input`, as (source, excerpt with brackets, time).
fn summary_hits(library: &Library, input: &str) -> Vec<(Id, String, Option<i64>)> {
    library
        .search(input, 50)
        .unwrap()
        .into_iter()
        .filter(|hit| matches!(hit.target, HitTarget::Summary { .. }))
        .map(|hit| {
            let excerpt = hit
                .excerpt
                .replace(HIGHLIGHT_START, "[")
                .replace(HIGHLIGHT_END, "]");
            (hit.source_id, excerpt, hit.at_ms)
        })
        .collect()
}

/// How many rows the summary index holds, read beside the library.
fn indexed_rows(dir: &std::path::Path) -> i64 {
    rusqlite::Connection::open(dir.join(DATABASE_FILE))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM summary_search", [], |row| row.get(0))
        .unwrap()
}

fn sources_of(library: &Library, input: &str) -> Vec<Id> {
    library
        .search_sources(input, None, 50)
        .unwrap()
        .into_iter()
        .map(|result| result.item.source.id)
        .collect()
}

#[test]
fn the_text_and_key_points_of_a_summary_are_found() {
    let (_dir, _clock, mut library) = library();
    let (meeting, version) = meeting(&mut library);
    let stored = library
        .add_summary(
            version,
            &summary(
                "Lancio del portale",
                "Si rimanda il lancio del portale a gennaio.",
                vec![
                    KeyPoint::at("Il fornitore raddoppia il prezzo", 90_000),
                    KeyPoint::new("Nessuna data per la migrazione"),
                ],
            ),
        )
        .unwrap();

    // The body, with its match marked; a summary hit has no time.
    assert_eq!(
        summary_hits(&library, "gennaio"),
        [(
            meeting,
            "Si rimanda il lancio del portale a [gennaio].".to_owned(),
            None
        )]
    );
    // A key point with a time opens the meeting there; one without has none.
    assert_eq!(
        summary_hits(&library, "fornitore prezzo"),
        [(
            meeting,
            "Il [fornitore] raddoppia il [prezzo]".to_owned(),
            Some(90_000)
        )]
    );
    assert_eq!(summary_hits(&library, "migrazione")[0].2, None);
    // Case and accents are ignored, words are prefixes.
    assert_eq!(summary_hits(&library, "GENN").len(), 1);
    let hit = library.search("raddoppia", 10).unwrap();
    assert_eq!(
        hit[0].target,
        HitTarget::Summary {
            summary_id: stored.id
        }
    );

    // The summary's title is the meeting's: the title hit says it, not the summary too.
    let results = library.search_sources("lancio", None, 10).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].hits[0].target, HitTarget::Title);
    assert!(
        summary_hits(&library, "lancio")
            .iter()
            .all(|(_, excerpt, _)| excerpt.starts_with("Si rimanda"))
    );
    // Renamed by the user, the meeting is still found by the summary's title.
    library
        .set_title(meeting, "Riunione del lunedì", TitleOrigin::User)
        .unwrap();
    assert!(
        summary_hits(&library, "lancio")
            .iter()
            .any(|(_, excerpt, _)| excerpt == "[Lancio] del portale")
    );
    assert_eq!(sources_of(&library, "lancio portale"), [meeting]);
}

#[test]
fn a_summary_generated_again_or_edited_replaces_the_one_before() {
    let (dir, clock, mut library) = library();
    let (meeting, version) = meeting(&mut library);
    library
        .add_summary(
            version,
            &summary(
                "Riunione",
                "Si parla di cammelli.",
                vec![KeyPoint::new("Cammelli")],
            ),
        )
        .unwrap();
    assert_eq!(sources_of(&library, "cammelli"), [meeting]);

    clock.advance(MINUTE);
    library
        .add_summary(
            version,
            &summary("Riunione", "Si parla di dromedari.", vec![]),
        )
        .unwrap();
    assert!(sources_of(&library, "cammelli").is_empty());
    assert_eq!(sources_of(&library, "dromedari"), [meeting]);

    // The user's edit is the newest summary.
    clock.advance(MINUTE);
    library
        .edit_summary(
            meeting,
            "Si parla di alpaca.",
            &[KeyPoint::at("Lama", 5_000)],
        )
        .unwrap();
    assert!(sources_of(&library, "dromedari").is_empty());
    assert_eq!(sources_of(&library, "alpaca"), [meeting]);
    assert_eq!(summary_hits(&library, "lama")[0].2, Some(5_000));

    // Transcribed again, the meeting's summary is that of its new version: the old one
    // is not searched any more, as the old transcript is not.
    clock.advance(MINUTE);
    let second = library
        .add_transcription(meeting, "engine", &[segment(0, "Di nuovo.")])
        .unwrap()
        .id;
    assert!(sources_of(&library, "alpaca").is_empty());
    library
        .add_summary(second, &summary("Riunione", "Si parla di yak.", vec![]))
        .unwrap();
    assert_eq!(sources_of(&library, "yak"), [meeting]);

    // Only the newest summary of each version stays in the index: the edit of the
    // first (its text, its title and one key point) and the summary of the second.
    assert_eq!(library.search("parla", 10).unwrap().len(), 1);
    assert_eq!(indexed_rows(dir.path()), 3 + 2);
}

#[test]
fn a_summary_in_the_trash_is_not_found_until_restored_and_goes_with_its_source() {
    let (dir, clock, mut library) = library();
    let (meeting, version) = meeting(&mut library);
    let note = library.create_note("", "Un appunto").unwrap();
    let note_version = library.current_version(note.id).unwrap().unwrap().id;
    library
        .add_summary(version, &summary("Riunione", "Budget approvato.", vec![]))
        .unwrap();
    library
        .add_summary(
            note_version,
            &summary("Appunto", "Budget da rivedere.", vec![]),
        )
        .unwrap();
    let mut both = vec![meeting, note.id];
    both.sort();
    let mut found = sources_of(&library, "budget");
    found.sort();
    assert_eq!(found, both, "a note's summary is searched too");

    library.trash(meeting).unwrap();
    assert_eq!(sources_of(&library, "budget"), [note.id]);
    library.restore(meeting).unwrap();
    assert_eq!(sources_of(&library, "budget").len(), 2);

    library.trash(meeting).unwrap();
    clock.advance(31 * DAY);
    let purged = library.purge_trash(clock.now()).unwrap();
    assert_eq!(purged.sources, [meeting]);
    assert_eq!(sources_of(&library, "budget"), [note.id]);
    assert_eq!(summary_hits(&library, "approvato"), []);
    // Its rows went with it: the note's title and text are left.
    assert_eq!(indexed_rows(dir.path()), 2);
}
