//! The search of the search box (#369): every word typed, and, when that finds nothing,
//! any of the words, most words and rarer words first. Driven headless through the core
//! API.

mod common;

use common::knowledge::user_creates;
use common::{MINUTE, library};
use serde_json::json;
use trama_core::storage::*;

fn titles(found: &SourceResults) -> Vec<String> {
    found
        .results
        .iter()
        .map(|result| result.item.source.title.clone())
        .collect()
}

fn marked(excerpt: &str) -> String {
    excerpt
        .replace(HIGHLIGHT_START, "[")
        .replace(HIGHLIGHT_END, "]")
}

#[test]
fn any_word_only_when_every_word_finds_nothing() {
    let (_dir, _clock, mut library) = library();
    library
        .create_note("Marketing", "Il budget del marketing per il 2027")
        .unwrap();

    // Every word is somewhere: the search as typed, as before.
    let all = library.find_sources("budget marketing", None, 10).unwrap();
    assert_eq!(all.matched, Matched::AllWords);
    assert_eq!(
        all.results,
        library
            .search_sources("budget marketing", None, 10)
            .unwrap()
    );

    // A word that is nowhere: the sources with the others, said so.
    let some = library
        .find_sources("quanto era il budget del marketing?", None, 10)
        .unwrap();
    assert_eq!(some.matched, Matched::SomeWords);
    assert_eq!(titles(&some), ["Marketing"]);
    let hit = &some.results[0].hits;
    assert_eq!(hit[0].target, HitTarget::Title);
    assert_eq!(marked(&hit[0].excerpt), "[Marketing]");
    assert_eq!(
        marked(&hit[1].excerpt),
        "Il [budget] [del] [marketing] per il 2027"
    );

    // One word typed, a prefix or a name, is searched as typed and nothing else.
    for input in ["fantasma", "budg", "Ricci", "dell'app"] {
        let found = library.find_sources(input, None, 10).unwrap();
        assert_eq!(found.matched, Matched::AllWords, "{input}");
        assert_eq!(
            found.results,
            library.search_sources(input, None, 10).unwrap(),
            "{input}"
        );
    }
    // Only words of fewer than three characters: nothing to fall back on.
    let short = library.find_sources("il di 27", None, 10).unwrap();
    assert_eq!((short.matched, short.results.len()), (Matched::AllWords, 0));
    // Nothing at all has any of the words: nothing, from the any-word search.
    let none = library.find_sources("zebre giraffe", None, 10).unwrap();
    assert_eq!((none.matched, none.results.len()), (Matched::SomeWords, 0));
}

#[test]
fn sources_with_more_of_the_words_come_first_then_rarer_words() {
    let (_dir, clock, mut library) = library();
    // Many notes have the common word, one has the rare one, one has two words.
    for n in 0..6 {
        library
            .create_note(&format!("Nota {n}"), "Le notifiche arrivano ogni giorno")
            .unwrap();
        clock.advance(MINUTE);
    }
    library
        .create_note("Fornitore", "Il fornitore di Ghianda costa troppo")
        .unwrap();
    clock.advance(MINUTE);
    library
        .create_note(
            "Decisione",
            "Le notifiche push si mandano solo con consenso",
        )
        .unwrap();

    let found = library
        .find_sources(
            "perché le notifiche push di Ghianda vanno all'estero?",
            None,
            10,
        )
        .unwrap();
    assert_eq!(found.matched, Matched::SomeWords);
    let order = titles(&found);
    // Two words ("notifiche", "push") first; then the rare "ghianda" before the six
    // notes that only have the common "notifiche".
    assert_eq!(order[0], "Decisione");
    assert_eq!(order[1], "Fornitore");
    assert_eq!(order.len(), 8);
    assert!(order[2..].iter().all(|title| title.starts_with("Nota")));
}

#[test]
fn a_title_with_more_words_beats_a_text_with_fewer() {
    let (_dir, clock, mut library) = library();
    library
        .create_note("Varie", "Si parla del portale, poi d'altro")
        .unwrap();
    clock.advance(MINUTE);
    library
        .create_note("Rilascio del portale", "nessuna parola utile")
        .unwrap();
    let found = library
        .find_sources("quando parte il rilascio del portale?", None, 10)
        .unwrap();
    assert_eq!(found.matched, Matched::SomeWords);
    assert_eq!(titles(&found), ["Rilascio del portale", "Varie"]);
    assert_eq!(
        marked(&found.results[0].hits[0].excerpt),
        "[Rilascio] [del] [portale]"
    );
    // The kind is kept.
    let meetings = library
        .find_sources(
            "quando parte il rilascio del portale?",
            Some(SourceKind::Meeting),
            10,
        )
        .unwrap();
    assert!(meetings.results.is_empty());
}

#[test]
fn the_knowledge_falls_back_to_any_word_too() {
    let (_dir, _clock, mut library) = library();
    let project = user_creates(
        &mut library,
        TargetKind::Project,
        json!({"name": "Ghianda"}),
    );
    let fields = |text: &str| {
        json!({
            "kind": "decision",
            "text": text,
            "state": "active",
            "project_id": project.to_string(),
        })
    };
    user_creates(
        &mut library,
        TargetKind::Item,
        fields("Le notifiche push si inviano solo con consenso"),
    );
    user_creates(
        &mut library,
        TargetKind::Item,
        fields("Le notifiche del gestionale restano via email"),
    );

    // Every word in one item: as typed.
    let all = library.find_knowledge("notifiche push", 10).unwrap();
    assert_eq!(all.matched, Matched::AllWords);
    assert_eq!(all.items.len(), 1);

    // The project's name is not a word of the item: some of the words.
    let some = library
        .find_knowledge("cosa si è deciso sulle notifiche push di Ghianda?", 10)
        .unwrap();
    assert_eq!(some.matched, Matched::SomeWords);
    assert_eq!(
        marked(&some.items[0].excerpt),
        "Le [notifiche] [push] si inviano solo con consenso"
    );
    assert_eq!(some.items.len(), 2);
    assert_eq!(some.projects.len(), 1);
    assert_eq!(marked(&some.projects[0].excerpt), "[Ghianda]");

    // One word typed: as typed.
    let one = library.find_knowledge("zebra", 10).unwrap();
    assert_eq!((one.matched, one.is_empty()), (Matched::AllWords, true));
}
