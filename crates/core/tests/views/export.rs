//! The files of an export (#388) on the fixture library: each Markdown file pinned in
//! English and in Italian (`tests/golden/export/<locale>/`), and the bundle of the whole
//! library. `TRAMA_UPDATE_GOLDEN=1` writes the files again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use trama_core::export::render::Links;
use trama_core::export::{
    ExportError, Format, Labels, export_library, person_doc, project_doc, render_person,
    render_project, render_source, source_doc,
};
use trama_core::knowledge::views::ViewError;
use trama_core::storage::{ItemFilter, KeyPoint, NewDocument, NewSummary, Role, original_path};

use super::*;

fn format(locale: &str) -> Format {
    let labels = match locale {
        "it" => Labels {
            me: "Io".into(),
            others: "Altri".into(),
            note: "Nota".into(),
        },
        _ => Labels {
            me: "Me".into(),
            others: "Others".into(),
            note: "Note".into(),
        },
    };
    Format::with_offset(locale, labels, |_| 0).unwrap()
}

/// The fixture, with a summary of the kickoff that tries a link, HTML and a heading.
fn library() -> Fixture {
    let mut f = main_library::fixture();
    let kickoff = f.id("kickoff");
    let version = f.library.current_version(kickoff).unwrap().unwrap();
    f.library
        .add_summary(
            version.id,
            &NewSummary {
                title: "Atlas kickoff".into(),
                body: "## Outcome\n\nThe team picks **OAuth** for the portal. See \
                       [the plan](https://example.com/plan) <b>now</b>.\n\n- Keys from Marco\n\
                       - Budget still open"
                    .into(),
                key_points: vec![
                    KeyPoint::at("OAuth for the SSO", 120_000),
                    KeyPoint::new("Budget open"),
                ],
                language: "en".into(),
                model: "test".into(),
                prompt_version: "test".into(),
            },
        )
        .unwrap();
    f
}

fn golden(locale: &str, name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/export")
        .join(locale)
        .join(format!("{name}.md"))
}

fn check(locale: &str, name: &str, text: &str) {
    let path = golden(locale, name);
    if std::env::var("TRAMA_UPDATE_GOLDEN").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .expect("the golden file exists")
        .replace('\r', "");
    assert_eq!(text, expected, "{locale}/{name}.md");
}

#[test]
fn every_file_is_pinned_in_english_and_italian() {
    let f = library();
    let links = Links::default();
    for locale in ["en", "it"] {
        let format = format(locale);
        for name in ["kickoff", "review", "roles"] {
            let doc = source_doc(&f.library, f.id(name)).unwrap();
            check(locale, name, &render_source(&doc, &format, &links));
        }
        for name in ["atlas", "old", "quiet"] {
            let doc = project_doc(&f.library, f.id(name)).unwrap();
            check(
                locale,
                &format!("project-{name}"),
                &render_project(&doc, &format, &links),
            );
        }
        for name in ["me", "giulia", "marco", "unrelated"] {
            let doc = person_doc(&f.library, f.id(name)).unwrap();
            check(
                locale,
                &format!("person-{name}"),
                &render_person(&doc, &format, &links),
            );
        }
    }
}

#[test]
fn what_is_in_the_trash_or_removed_has_no_file() {
    let f = library();
    assert!(matches!(
        source_doc(&f.library, f.id("trashed")),
        Err(ViewError::SourceNotFound)
    ));
    assert!(matches!(
        project_doc(&f.library, f.id("gone")),
        Err(ViewError::ProjectNotFound)
    ));
    assert!(matches!(
        person_doc(&f.library, f.id("removed_person")),
        Err(ViewError::PersonNotFound)
    ));
}

/// Every file under `dir`, as paths relative to it with `/`, sorted.
fn files_under(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else {
            let relative = path.strip_prefix(dir).unwrap();
            found.push(
                relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
            );
        }
    }
    found.sort();
    found
}

fn shared(f: Fixture) -> (tempfile::TempDir, SharedLibraryOf) {
    (f._dir, Arc::new(Mutex::new(f.library)))
}

type SharedLibraryOf = Arc<Mutex<Library>>;

#[test]
fn the_bundle_holds_the_library_and_a_manifest_that_checks_it() {
    let f = library();
    let items = f.library.items(&ItemFilter::default()).unwrap().len() as u32;
    let (_dir, library) = shared(f);
    let parent = tempfile::TempDir::new().unwrap();
    let mut steps = Vec::new();
    let report = export_library(
        &library,
        parent.path(),
        &format("en"),
        &mut |progress| steps.push(progress),
        &AtomicBool::new(false),
    )
    .unwrap();

    assert_eq!(
        report.path.file_name().unwrap().to_string_lossy(),
        "Trama export 2027-01-15"
    );
    // Nothing else beside it: the hidden folder was renamed.
    assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 1);
    let last = steps.last().unwrap();
    assert_eq!(last.done, last.total);
    assert_eq!(steps.len() as u32, last.total);

    let counts = report.counts;
    assert_eq!(
        (
            counts.meetings,
            counts.notes,
            counts.projects,
            counts.people
        ),
        (2, 2, 3, 4)
    );
    assert_eq!(counts.items, items);
    assert!(counts.changes > 0);

    let files = files_under(&report.path);
    assert_eq!(
        files,
        [
            "data/changes.json",
            "data/items.json",
            "data/people.json",
            "data/projects.json",
            "data/sources.json",
            "manifest.json",
            "meetings/2027-01-15-atlas-kickoff.md",
            "meetings/2027-01-15-meeting.md",
            "notes/2027-01-15-draft.md",
            "notes/2027-01-15-roles.md",
            "people/giulia-rossi.md",
            "people/marco-bassi.md",
            "people/sara-conti.md",
            "people/unrelated.md",
            "projects/atlas.md",
            "projects/old-archive.md",
            "projects/quiet.md",
        ]
    );

    // The manifest lists every other file, with its size and checksum.
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(report.path.join("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["formatVersion"], 1);
    assert_eq!(manifest["app"], "Trama");
    assert_eq!(manifest["locale"], "en");
    assert_eq!(manifest["counts"]["meetings"], 2);
    let listed = manifest["files"].as_array().unwrap();
    assert_eq!(listed.len(), files.len() - 1);
    for file in listed {
        let path = file["path"].as_str().unwrap();
        let bytes = std::fs::read(report.path.join(path)).unwrap();
        assert_eq!(file["size"], bytes.len() as u64, "{path}");
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(file["sha256"], digest, "{path}");
    }

    // Nothing from the trash: the trashed meeting's words, its item, its mention.
    for path in &files {
        let text = std::fs::read_to_string(report.path.join(path)).unwrap();
        assert!(!text.contains("vendor"), "{path} holds the trash");
        assert!(
            !text.contains("Removed Person"),
            "{path} holds a removed person"
        );
        assert!(
            !text.contains("A removed decision"),
            "{path} holds a removed item"
        );
        assert!(!text.contains('\r'), "{path} has CR line ends");
    }

    // A project links to its people and its sources, inside the bundle.
    let atlas = std::fs::read_to_string(report.path.join("projects/atlas.md")).unwrap();
    assert!(
        atlas.contains("[Giulia Rossi](../people/giulia-rossi.md)"),
        "{atlas}"
    );
    assert!(
        atlas.contains("[Atlas kickoff](../meetings/2027-01-15-atlas-kickoff.md)"),
        "{atlas}"
    );

    // The items carry their evidence, with the source and the moment.
    let items: Value = serde_json::from_str(
        &std::fs::read_to_string(report.path.join("data/items.json")).unwrap(),
    )
    .unwrap();
    let keys = items
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["text"] == "Send the keys")
        .unwrap();
    assert_eq!(keys["evidence"].as_array().unwrap().len(), 2);
    assert_eq!(keys["evidence"][0]["atMs"], 180_000);
    assert!(keys["evidence"][0]["sourceId"].is_string());
}

/// A document goes in as its text, with the copy of its file beside it; one whose copy
/// is gone goes in as its text alone (#433).
#[test]
fn a_document_goes_with_the_copy_of_its_file() {
    let mut f = library();
    let now = f.library.now();
    let mut add = |title: &str, text: &str, sha: char, keep: bool| {
        let id = uuid::Uuid::now_v7();
        let original = original_path(id, "docx");
        if keep {
            let dir = f.library.root().join(Library::document_dir(id));
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(f.library.root().join(&original), b"PK fake offer").unwrap();
        }
        f.library
            .import_document(&NewDocument {
                id,
                title,
                text,
                format: "docx",
                file_name: &format!("{title}.docx"),
                file_bytes: 13,
                sha256: &sha.to_string().repeat(64),
                original_path: Some(&original),
                occurred_at: now,
            })
            .unwrap()
            .unwrap()
    };
    let offer = add(
        "Supplier offer",
        "The quote comes on Friday.\n\nSee [the terms](https://evil.example).",
        'c',
        true,
    );
    let contract = add("Old contract", "Signed in March.", 'd', false);
    let (_dir, library) = shared(f);
    let parent = tempfile::TempDir::new().unwrap();
    let report = export_library(
        &library,
        parent.path(),
        &format("en"),
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();

    let counts = report.counts;
    assert_eq!((counts.meetings, counts.notes, counts.documents), (2, 2, 2));
    let documents: Vec<String> = files_under(&report.path)
        .into_iter()
        .filter(|path| path.starts_with("documents/"))
        .collect();
    assert_eq!(
        documents,
        [
            "documents/2027-01-15-old-contract.md",
            "documents/2027-01-15-supplier-offer.docx",
            "documents/2027-01-15-supplier-offer.md",
        ]
    );
    assert_eq!(
        std::fs::read(report.path.join("documents/2027-01-15-supplier-offer.docx")).unwrap(),
        b"PK fake offer"
    );

    let page = std::fs::read_to_string(report.path.join("documents/2027-01-15-supplier-offer.md"))
        .unwrap();
    assert!(
        page.contains(
            "- Original file: [Supplier offer.docx](../documents/2027-01-15-supplier-offer.docx)"
        ),
        "{page}"
    );
    assert!(page.contains("The quote comes on Friday."), "{page}");
    // A link in the text stays text.
    assert!(page.contains("\\[the terms\\]"), "{page}");
    let lost =
        std::fs::read_to_string(report.path.join("documents/2027-01-15-old-contract.md")).unwrap();
    assert!(
        lost.contains("- Original file: Old contract.docx\n"),
        "{lost}"
    );

    let sources: Value = serde_json::from_str(
        &std::fs::read_to_string(report.path.join("data/sources.json")).unwrap(),
    )
    .unwrap();
    let record = |id: Id| {
        sources
            .as_array()
            .unwrap()
            .iter()
            .find(|source| source["id"] == id.to_string())
            .unwrap()
            .clone()
    };
    assert_eq!(record(offer.id)["kind"], "document");
    assert_eq!(
        record(offer.id)["original"],
        "documents/2027-01-15-supplier-offer.docx"
    );
    assert!(record(contract.id)["original"].is_null());
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(report.path.join("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["counts"]["documents"], 2);
    assert!(
        manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == "documents/2027-01-15-supplier-offer.docx")
    );
}

/// A quote of a PDF says its page in the document's file, in English and Italian (#433).
#[test]
fn a_quote_of_a_pdf_says_its_page() {
    let mut f = library();
    let id = uuid::Uuid::now_v7();
    let now = f.library.now();
    f.library
        .import_document(&NewDocument {
            id,
            title: "Budget",
            text: "Revenue is growing\n\nCosts stay at the 2025 level",
            format: "pdf",
            file_name: "Budget.pdf",
            file_bytes: 1_000,
            sha256: &"e".repeat(64),
            original_path: None,
            occurred_at: now,
        })
        .unwrap()
        .unwrap();
    let version = f.library.current_version(id).unwrap().unwrap();
    f.library.set_document_pages(version.id, &[0, 20]).unwrap();
    let quote = "Costs stay at the 2025 level";
    f.library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "decision", "text": "Keep costs flat"})),
            )
            .with_evidence(vec![NewEvidence {
                role: EvidenceRole::Opened,
                version_id: version.id,
                segment_id: None,
                recording_note_id: None,
                char_start: Some(20),
                char_end: Some(20 + quote.len() as u32),
                quote: quote.into(),
            }]),
        )
        .unwrap();
    let doc = source_doc(&f.library, id).unwrap();
    let links = Links::default();
    let english = render_source(&doc, &format("en"), &links);
    assert!(
        english.contains(&format!("  > {quote} (p. 2)")),
        "{english}"
    );
    let italian = render_source(&doc, &format("it"), &links);
    assert!(
        italian.contains(&format!("  > {quote} (p. 2)")),
        "{italian}"
    );
}

/// How long the export of a large library takes, and the longest step, which bounds how
/// long the library is held at a time. Not run by default: it builds 2,000 meetings.
///
/// `cargo test -p trama-core --test views export::a_large -- --ignored --nocapture`
#[test]
#[ignore = "builds a library of 2,000 meetings"]
fn a_large_library_is_exported_in_short_steps() {
    use std::time::{Duration, Instant};

    const MEETINGS: usize = 2_000;
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let built = Instant::now();
    let projects: Vec<Id> = (0..20)
        .map(|n| {
            library
                .apply_change(NewChange::create(
                    Actor::User,
                    TargetKind::Project,
                    fields(json!({ "name": format!("Project {n}") })),
                ))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        })
        .collect();
    let people: Vec<Id> = (0..50)
        .map(|n| {
            library
                .apply_change(NewChange::create(
                    Actor::User,
                    TargetKind::Person,
                    fields(json!({ "name": format!("Person {n}") })),
                ))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        })
        .collect();
    for n in 0..MEETINGS {
        let source = library
            .create_meeting("en", T0 + n as i64 * 3_600_000)
            .unwrap();
        let segments: Vec<NewSegment> = (0..60)
            .map(|i| NewSegment {
                role: if i % 2 == 0 { Role::Me } else { Role::Others },
                start_ms: i * 20_000,
                end_ms: i * 20_000 + 15_000,
                text: format!("Line {i} of meeting {n}, about the plan and the next steps."),
            })
            .collect();
        let version = library
            .complete_transcription(source.id, "test", &segments)
            .unwrap();
        library
            .add_summary(
                version.id,
                &NewSummary {
                    title: format!("Meeting {n}"),
                    body: "We talked about the plan.\n\n- One\n- Two".into(),
                    key_points: vec![KeyPoint::at("The plan", 20_000)],
                    language: "en".into(),
                    model: "test".into(),
                    prompt_version: "test".into(),
                },
            )
            .unwrap();
        let project = projects[n % projects.len()];
        library
            .apply_change(NewChange::assign(Actor::User, source.id, project, None))
            .unwrap();
        let said = library.segments(version.id).unwrap();
        for (k, kind) in ["decision", "action", "open_question"].iter().enumerate() {
            let segment = &said[k * 3 + 1];
            let mut values = json!({ "kind": kind, "text": format!("Item {k} of meeting {n}"),
                                     "project_id": project.to_string() });
            if *kind == "action" {
                values["owner_id"] = json!(people[n % people.len()].to_string());
            }
            library
                .apply_change(
                    NewChange::create(Actor::Curator, TargetKind::Item, fields(values))
                        .with_evidence(vec![NewEvidence {
                            role: EvidenceRole::Opened,
                            version_id: version.id,
                            segment_id: Some(segment.id),
                            recording_note_id: None,
                            char_start: None,
                            char_end: None,
                            quote: segment.text.clone(),
                        }]),
                )
                .unwrap();
        }
    }
    eprintln!("built {MEETINGS} meetings in {:?}", built.elapsed());

    let library: SharedLibraryOf = Arc::new(Mutex::new(library));
    let parent = tempfile::TempDir::new().unwrap();
    let started = Instant::now();
    let mut last = Instant::now();
    let mut longest = (Duration::ZERO, 0);
    let mut gaps = Vec::new();
    let report = export_library(
        &library,
        parent.path(),
        &format("en"),
        &mut |progress| {
            let gap = last.elapsed();
            gaps.push(gap);
            if gap > longest.0 {
                longest = (gap, progress.done);
            }
            last = Instant::now();
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    // The time of each kind of step: the sources, the projects, the people, the items,
    // then the history and the JSON.
    let sum = |range: std::ops::Range<usize>| gaps[range].iter().sum::<Duration>();
    eprintln!(
        "sources {:?}, projects {:?}, people {:?}, items {:?}, history and data {:?}",
        sum(0..MEETINGS),
        sum(MEETINGS..MEETINGS + 20),
        sum(MEETINGS + 20..MEETINGS + 71),
        sum(MEETINGS + 71..MEETINGS + 72),
        sum(MEETINGS + 72..MEETINGS + 73),
    );
    let size: u64 = files_under(&report.path)
        .iter()
        .map(|path| std::fs::metadata(report.path.join(path)).unwrap().len())
        .sum();
    eprintln!(
        "exported {:?} in {:?}; longest step {:?} (step {} of {}); {} MB",
        report.counts,
        started.elapsed(),
        longest.0,
        longest.1,
        MEETINGS + 20 + 51 + 2,
        size / 1_000_000
    );
    assert_eq!(report.counts.meetings as usize, MEETINGS);
}

#[test]
fn a_bundle_is_never_written_inside_the_library() {
    let (dir, library) = shared(library());
    let inside = dir.path().join("exports");
    std::fs::create_dir(&inside).unwrap();
    let refused = export_library(
        &library,
        &inside,
        &format("en"),
        &mut |_| {},
        &AtomicBool::new(false),
    );
    assert!(matches!(refused, Err(ExportError::InsideLibrary)));
    assert_eq!(std::fs::read_dir(&inside).unwrap().count(), 0);
    let missing = export_library(
        &library,
        &dir.path().join("nowhere"),
        &format("en"),
        &mut |_| {},
        &AtomicBool::new(false),
    );
    assert!(matches!(missing, Err(ExportError::Destination)));
}

#[test]
fn a_cancelled_export_leaves_nothing() {
    let (_dir, library) = shared(library());
    let parent = tempfile::TempDir::new().unwrap();
    let cancel = AtomicBool::new(false);
    let result = export_library(
        &library,
        parent.path(),
        &format("en"),
        &mut |progress| {
            if progress.done == 3 {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );
    assert!(matches!(result, Err(ExportError::Cancelled)));
    assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn an_existing_folder_is_never_written_into() {
    let (_dir, library) = shared(library());
    let parent = tempfile::TempDir::new().unwrap();
    let existing = parent.path().join("Trama export 2027-01-15");
    std::fs::create_dir(&existing).unwrap();
    std::fs::write(existing.join("mine.txt"), "keep me").unwrap();
    let report = export_library(
        &library,
        parent.path(),
        &format("it"),
        &mut |_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        report.path.file_name().unwrap().to_string_lossy(),
        "Trama export 2027-01-15 (2)"
    );
    assert_eq!(files_under(&existing), ["mine.txt"]);
    assert_eq!(
        std::fs::read_to_string(existing.join("mine.txt")).unwrap(),
        "keep me"
    );
    // In Italian, the names of untitled records too.
    assert!(report.path.join("notes/2027-01-15-draft.md").is_file());
    let manifest = std::fs::read_to_string(report.path.join("manifest.json")).unwrap();
    assert!(manifest.contains("\"locale\": \"it\""));
}
