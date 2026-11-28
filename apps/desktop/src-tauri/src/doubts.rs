//! The review queue of doubts (ADR 0009, "Doubts"): the cards the Doubts screen shows, the
//! answers, skips and their undo, the count in the sidebar, and the notification when the
//! curator asks new doubts.

use fluent_bundle::FluentArgs;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_notification::NotificationExt;
use trama_core::i18n::Localizer;
use trama_core::jobs::lock;
use trama_core::storage::{
    Doubt, DoubtAnswer, DoubtKind, DoubtOption, DoubtState, Evidence, Id, Job, JobKind, JobState,
    Library, Operation, ProjectColor, ProjectOverrides, ProposedChange,
};

use crate::jobs::Core;
use crate::knowledge::{
    CitationPayload, Citations, clean_name, kind_str, live_person, live_project, parse_id,
    storage_error, valid_icon,
};
use crate::notes::{SourcePayload, source_payload};
use crate::settings::Settings;

/// Sent to the frontend when the doubts waiting change outside its own actions (the
/// curator asked new ones), with how many are waiting.
pub const DOUBTS_EVENT: &str = "doubts";

/// A project as a doubt proposes it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProposedProjectPayload {
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub color: Option<String>,
}

/// What a doubt is about, read from the changes its proposal would make.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoubtSubjectPayload {
    /// The statement, the person or the action the question is about.
    pub text: Option<String>,
    /// The other side: the known item it updates or replaces, the new statement about an
    /// action, the known person they may be.
    pub other: Option<String>,
    /// `decision`, `action`, `requirement` or `openQuestion`.
    pub item_kind: Option<&'static str>,
    /// For an item: the proposal updates a known item rather than adding one.
    pub updates: bool,
    /// For a new project, or the project of an assignment.
    pub project: Option<ProposedProjectPayload>,
}

/// One answer on a card.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoubtOptionPayload {
    /// `yes`, `no` or `person:<id>`.
    pub key: String,
    /// For `person:<id>`: their name.
    pub person: Option<String>,
}

/// A card of the Doubts screen.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoubtCardPayload {
    pub id: String,
    /// `newProject`, `assignment`, `samePerson`, `item`, `closeAction` or
    /// `replaceDecision`.
    pub kind: &'static str,
    /// `open` or `skipped`.
    pub state: &'static str,
    pub created_at: i64,
    pub confidence: Option<f64>,
    pub source: Option<SourcePayload>,
    /// Why the curator has a doubt: the quotes, with their moment or passage.
    pub quotes: Vec<CitationPayload>,
    /// The key of the option the curator proposes.
    pub proposal: String,
    pub options: Vec<DoubtOptionPayload>,
    pub subject: DoubtSubjectPayload,
}

/// "Yes, but": the name, icon and colour the user gives a new project.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectOverridesPayload {
    pub name: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
}

const fn kind_name(kind: DoubtKind) -> &'static str {
    match kind {
        DoubtKind::NewProject => "newProject",
        DoubtKind::Assignment => "assignment",
        DoubtKind::SamePerson => "samePerson",
        DoubtKind::Item => "item",
        DoubtKind::CloseAction => "closeAction",
        DoubtKind::ReplaceDecision => "replaceDecision",
    }
}

fn text_of(change: &ProposedChange, key: &str) -> Option<String> {
    change
        .after
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn id_of(change: &ProposedChange, key: &str) -> Option<Id> {
    text_of(change, key).and_then(|id| Id::parse_str(&id).ok())
}

fn item_kind_of(change: &ProposedChange) -> Option<&'static str> {
    match text_of(change, "kind")?.as_str() {
        "decision" => Some("decision"),
        "action" => Some("action"),
        "requirement" => Some("requirement"),
        "open_question" | "openQuestion" => Some("openQuestion"),
        _ => None,
    }
}

/// The first change of an option.
fn first<'a>(doubt: &'a Doubt, key: &str) -> Option<&'a ProposedChange> {
    doubt
        .question
        .options
        .iter()
        .find(|option| option.key == key)?
        .changes
        .first()
}

fn proposal(doubt: &Doubt) -> Option<&ProposedChange> {
    first(doubt, &doubt.question.proposal)
}

fn project_preview(library: &Library, id: Id) -> Option<ProposedProjectPayload> {
    let project = live_project(library, id).ok()??;
    Some(ProposedProjectPayload {
        name: project.name,
        description: project.description,
        icon: project.icon,
        color: project.color.map(|c| c.as_str().to_owned()),
    })
}

fn person_name(library: &Library, id: Id) -> Option<String> {
    live_person(library, id).ok()?.map(|person| person.name)
}

/// The known item a change is about.
fn item_text(library: &Library, id: Option<Id>) -> Option<(String, &'static str)> {
    let item = library.item(id?).ok()?.item;
    Some((item.text, kind_str(item.kind)))
}

fn subject(library: &Library, doubt: &Doubt) -> DoubtSubjectPayload {
    let mut subject = DoubtSubjectPayload::default();
    let Some(change) = proposal(doubt) else {
        return subject;
    };
    match doubt.kind {
        DoubtKind::NewProject => {
            subject.project = Some(ProposedProjectPayload {
                name: text_of(change, "name").unwrap_or_default(),
                description: text_of(change, "description").unwrap_or_default(),
                icon: text_of(change, "icon"),
                color: text_of(change, "color"),
            });
        }
        DoubtKind::Assignment => {
            subject.project =
                id_of(change, "project_id").and_then(|id| project_preview(library, id));
        }
        DoubtKind::SamePerson => {
            subject.text = change.target_id.and_then(|id| person_name(library, id));
            subject.other = id_of(change, "merged_into_id").and_then(|id| person_name(library, id));
        }
        DoubtKind::Item => {
            if change.operation == Operation::Create {
                subject.text = text_of(change, "text");
                subject.item_kind = item_kind_of(change);
            } else {
                subject.updates = true;
                let known = item_text(library, change.target_id);
                let own = first(doubt, "no");
                subject.text = text_of(change, "text")
                    .or_else(|| own.and_then(|own| text_of(own, "text")))
                    .or_else(|| doubt.evidence.first().map(|e| e.quote.clone()));
                subject.item_kind = known
                    .as_ref()
                    .map(|(_, kind)| *kind)
                    .or_else(|| own.and_then(item_kind_of));
                subject.other = known.map(|(text, _)| text);
            }
        }
        DoubtKind::CloseAction => {
            let known = item_text(library, change.target_id);
            subject.item_kind = Some("action");
            subject.text = known.map(|(text, _)| text);
            subject.other = first(doubt, "no").and_then(|own| text_of(own, "text"));
        }
        DoubtKind::ReplaceDecision => {
            subject.item_kind = Some("decision");
            subject.other = item_text(library, change.target_id).map(|(text, _)| text);
            subject.text = item_text(library, id_of(change, "replaced_by_id"))
                .map(|(text, _)| text)
                .or_else(|| doubt.evidence.first().map(|e| e.quote.clone()));
        }
    }
    subject
}

fn option_payload(library: &Library, option: &DoubtOption) -> DoubtOptionPayload {
    let person = option
        .key
        .strip_prefix("person:")
        .and_then(|id| Id::parse_str(id).ok())
        .and_then(|id| person_name(library, id));
    DoubtOptionPayload {
        key: option.key.clone(),
        person,
    }
}

fn card(library: &Library, doubt: &Doubt) -> Result<DoubtCardPayload, String> {
    let mut citations = Citations::new(library);
    let quotes = doubt
        .evidence
        .iter()
        .filter_map(|quote| {
            citations.citation(&Evidence {
                id: Id::nil(),
                item_id: None,
                person_id: None,
                change_id: None,
                role: quote.role,
                version_id: quote.version_id,
                segment_id: quote.segment_id,
                recording_note_id: quote.recording_note_id,
                char_start: quote.char_start,
                char_end: quote.char_end,
                quote: quote.quote.clone(),
                created_at: doubt.created_at,
            })
        })
        .collect();
    let source = match library.doubt_source(doubt).map_err(storage_error)? {
        Some(id) => library
            .source_items(&[id])
            .map_err(storage_error)?
            .first()
            .map(source_payload),
        None => None,
    };
    Ok(DoubtCardPayload {
        id: doubt.id.to_string(),
        kind: kind_name(doubt.kind),
        state: if doubt.state == DoubtState::Skipped {
            "skipped"
        } else {
            "open"
        },
        created_at: doubt.created_at,
        confidence: doubt.question.confidence,
        source,
        quotes,
        proposal: doubt.question.proposal.clone(),
        options: doubt
            .question
            .options
            .iter()
            .map(|option| option_payload(library, option))
            .collect(),
        subject: subject(library, doubt),
    })
}

/// The doubts waiting, open or skipped, oldest first.
pub fn cards(library: &Library) -> Result<Vec<DoubtCardPayload>, String> {
    library
        .pending_doubts()
        .map_err(storage_error)?
        .iter()
        .map(|doubt| card(library, doubt))
        .collect()
}

fn overrides(payload: ProjectOverridesPayload) -> Result<ProjectOverrides, String> {
    let name = match payload.name {
        Some(name) => {
            let name = clean_name(&name);
            if name.is_empty() {
                return Err("empty_name".to_owned());
            }
            Some(name)
        }
        None => None,
    };
    if let Some(icon) = &payload.icon
        && !valid_icon(icon)
    {
        return Err("invalid_icon".to_owned());
    }
    let color = payload
        .color
        .map(|color| color.parse::<ProjectColor>())
        .transpose()
        .map_err(|_| "invalid_color".to_owned())?;
    Ok(ProjectOverrides {
        name,
        icon: payload.icon,
        color,
    })
}

/// Answers a doubt with one of its options; for a new project, maybe with another name,
/// icon or colour.
pub fn answer(
    library: &mut Library,
    id: Id,
    option: &str,
    project: Option<ProjectOverridesPayload>,
) -> Result<(), String> {
    let project = project.map(overrides).transpose()?;
    library
        .answer_doubt(
            id,
            DoubtAnswer {
                option: option.to_owned(),
                project,
            },
        )
        .map_err(storage_error)
        .map(drop)
}

/// The doubts waiting, as cards.
#[tauri::command]
pub fn list_doubts(core: State<'_, Core>) -> Result<Vec<DoubtCardPayload>, String> {
    cards(&lock(&core.library))
}

/// How many doubts are waiting, for the sidebar.
#[tauri::command]
pub fn doubt_count(core: State<'_, Core>) -> Result<u32, String> {
    lock(&core.library)
        .pending_doubt_count()
        .map_err(storage_error)
}

#[tauri::command]
pub fn answer_doubt(
    core: State<'_, Core>,
    id: String,
    option: String,
    project: Option<ProjectOverridesPayload>,
) -> Result<(), String> {
    answer(&mut lock(&core.library), parse_id(&id)?, &option, project)
}

/// Puts a doubt aside; it keeps waiting.
#[tauri::command]
pub fn skip_doubt(core: State<'_, Core>, id: String) -> Result<(), String> {
    lock(&core.library)
        .skip_doubt(parse_id(&id)?)
        .map_err(storage_error)
        .map(drop)
}

/// Opens a skipped doubt again (undoing a skip, or reviewing the skipped ones).
#[tauri::command]
pub fn reopen_doubt(core: State<'_, Core>, id: String) -> Result<(), String> {
    lock(&core.library)
        .reopen_doubt(parse_id(&id)?)
        .map_err(storage_error)
        .map(drop)
}

/// Takes an answer back: its changes are undone and the doubt is open again.
#[tauri::command]
pub fn unanswer_doubt(core: State<'_, Core>, id: String) -> Result<(), String> {
    lock(&core.library)
        .unanswer_doubt(parse_id(&id)?)
        .map_err(storage_error)
        .map(drop)
}

/// The title and body of the new-doubts notification: how many, and from which source.
fn notification_text(l10n: &Localizer, count: u32, title: Option<String>) -> (String, String) {
    let mut args = FluentArgs::new();
    args.set("count", count);
    let heading = l10n.message("doubts-new-title", Some(&args));
    let body = match title {
        Some(title) => {
            let mut args = FluentArgs::new();
            args.set("title", title);
            l10n.message("doubts-new-body-source", Some(&args))
        }
        None => l10n.message("doubts-new-body", None),
    };
    (heading, body)
}

/// Called for every job change: when a run of the curator ends, tells the frontend how
/// many doubts are waiting and, if it asked new ones while the window is in the
/// background, shows a notification (unless turned off in Settings).
pub fn on_job<R: Runtime>(app: &AppHandle<R>, job: &Job) {
    if job.kind != JobKind::Curate || !matches!(job.state, JobState::Done | JobState::Failed) {
        return;
    }
    let (job_id, source_id) = (job.id, job.target_id);
    let app = app.clone();
    // Job events may arrive while the runner holds the library: read it from another
    // thread.
    std::thread::spawn(move || {
        let Some(core) = app.try_state::<Core>() else {
            return;
        };
        let (waiting, new, title) = {
            let library = lock(&core.library);
            let waiting = library.pending_doubt_count().unwrap_or(0);
            let new = library.open_doubts_of_job(job_id).unwrap_or(0);
            let title = library
                .source(source_id)
                .ok()
                .map(|source| source.title)
                .filter(|title| !title.is_empty());
            (waiting, new, title)
        };
        if let Err(err) = app.emit(DOUBTS_EVENT, waiting) {
            eprintln!("trama: cannot send the doubt count to the frontend: {err}");
        }
        let enabled = app
            .try_state::<Settings>()
            .is_some_and(|settings| settings.config().notify_doubts);
        let focused = app
            .get_webview_window("main")
            .and_then(|window| window.is_focused().ok())
            .unwrap_or(false);
        if new == 0 || !enabled || focused {
            return;
        }
        let Some(l10n) = crate::localizer(&app) else {
            return;
        };
        let (heading, body) = notification_text(&l10n, new, title);
        if let Err(err) = app
            .notification()
            .builder()
            .title(heading)
            .body(body)
            .show()
        {
            eprintln!("trama: cannot show the doubts notification: {err}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use trama_core::storage::{
        Actor, DoubtQuestion, EvidenceRole, Fields, NewChange, NewDoubt, NewEvidence, TargetKind,
    };

    fn fields(value: Value) -> Fields {
        match value {
            Value::Object(map) => map,
            _ => panic!("fields are an object"),
        }
    }

    fn open() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path()).unwrap();
        (dir, library)
    }

    fn proposed(
        operation: Operation,
        kind: TargetKind,
        id: Option<Id>,
        after: Value,
    ) -> ProposedChange {
        ProposedChange {
            operation,
            target_kind: kind,
            target_id: id,
            after: fields(after),
            evidence: vec![],
            depends_on: None,
            depends_on_id: None,
        }
    }

    fn ask(
        library: &mut Library,
        kind: DoubtKind,
        options: Vec<DoubtOption>,
        evidence: Vec<NewEvidence>,
    ) -> Doubt {
        library
            .add_doubt(NewDoubt {
                kind,
                curation_id: None,
                question: DoubtQuestion {
                    proposal: options[0].key.clone(),
                    confidence: Some(0.6),
                    options,
                },
                evidence,
            })
            .unwrap()
    }

    fn yes_no(yes: Vec<ProposedChange>) -> Vec<DoubtOption> {
        vec![
            DoubtOption {
                key: "yes".into(),
                changes: yes,
            },
            DoubtOption {
                key: "no".into(),
                changes: vec![],
            },
        ]
    }

    /// A new project from a note, with the quote that suggested it.
    fn new_project(library: &mut Library) -> (Doubt, trama_core::storage::Source) {
        let source = library
            .create_note("Weekly", "We start Orion with the client in January.")
            .unwrap();
        let version = library.current_version(source.id).unwrap().unwrap();
        let project = Id::now_v7();
        let mut assign = proposed(
            Operation::Assign,
            TargetKind::Assignment,
            None,
            json!({"source_id": source.id.to_string(), "project_id": project.to_string()}),
        );
        assign.depends_on = Some(0);
        let doubt = ask(
            library,
            DoubtKind::NewProject,
            yes_no(vec![
                proposed(
                    Operation::Create,
                    TargetKind::Project,
                    Some(project),
                    json!({"name": "Orion", "description": "The client portal"}),
                ),
                assign,
            ]),
            vec![NewEvidence {
                role: EvidenceRole::Mentioned,
                version_id: version.id,
                segment_id: None,
                recording_note_id: None,
                char_start: Some(9),
                char_end: Some(14),
                quote: "Orion".into(),
            }],
        );
        (doubt, source)
    }

    #[test]
    fn a_new_project_card_shows_the_proposal_its_source_and_quotes() {
        let (_dir, mut library) = open();
        let (doubt, source) = new_project(&mut library);
        let cards = cards(&library).unwrap();
        assert_eq!(cards.len(), 1);
        let card = &cards[0];
        assert_eq!(card.id, doubt.id.to_string());
        assert_eq!((card.kind, card.state), ("newProject", "open"));
        assert_eq!(card.proposal, "yes");
        assert_eq!(
            card.options
                .iter()
                .map(|o| o.key.as_str())
                .collect::<Vec<_>>(),
            ["yes", "no"]
        );
        let project = card.subject.project.as_ref().unwrap();
        assert_eq!(
            (project.name.as_str(), project.description.as_str()),
            ("Orion", "The client portal")
        );
        assert_eq!(card.source.as_ref().unwrap().id, source.id.to_string());
        assert_eq!(card.quotes[0].quote, "Orion");
        assert_eq!(card.quotes[0].char_start, Some(9));

        let json = serde_json::to_value(card).unwrap();
        assert_eq!(json["subject"]["project"]["name"], "Orion");
        assert_eq!(json["createdAt"], card.created_at);
    }

    #[test]
    fn yes_but_gives_the_new_project_another_name_icon_and_colour() {
        let (_dir, mut library) = open();
        let (doubt, _) = new_project(&mut library);
        let bad = ProjectOverridesPayload {
            name: Some("   ".into()),
            ..Default::default()
        };
        assert_eq!(
            answer(&mut library, doubt.id, "yes", Some(bad)).unwrap_err(),
            "empty_name"
        );
        let bad = ProjectOverridesPayload {
            color: Some("teal".into()),
            ..Default::default()
        };
        assert_eq!(
            answer(&mut library, doubt.id, "yes", Some(bad)).unwrap_err(),
            "invalid_color"
        );

        let but = ProjectOverridesPayload {
            name: Some("  Orion  Platform ".into()),
            icon: Some("rocket-launch".into()),
            color: Some("pc4".into()),
        };
        answer(&mut library, doubt.id, "yes", Some(but)).unwrap();
        let projects = library.projects().unwrap();
        let orion = projects
            .iter()
            .find(|p| p.name == "Orion Platform")
            .unwrap();
        assert_eq!(orion.icon.as_deref(), Some("rocket-launch"));
        assert_eq!(orion.color, Some(ProjectColor::Pc4));
        assert!(cards(&library).unwrap().is_empty());
        assert_eq!(library.pending_doubt_count().unwrap(), 0);
    }

    #[test]
    fn skipping_and_undoing_an_answer_bring_the_card_back() {
        let (_dir, mut library) = open();
        let (doubt, _) = new_project(&mut library);
        library.skip_doubt(doubt.id).unwrap();
        assert_eq!(cards(&library).unwrap()[0].state, "skipped");
        library.reopen_doubt(doubt.id).unwrap();
        answer(&mut library, doubt.id, "yes", None).unwrap();
        assert_eq!(library.projects().unwrap().len(), 1);
        library.unanswer_doubt(doubt.id).unwrap();
        assert!(
            library
                .projects()
                .unwrap()
                .iter()
                .all(|p| p.removed_at.is_some() || p.name != "Orion")
        );
        assert_eq!(cards(&library).unwrap()[0].state, "open");
    }

    #[test]
    fn same_person_cards_name_both_people() {
        let (_dir, mut library) = open();
        let mut person = |name: &str| {
            library
                .apply_change(NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": name})),
                ))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let known = person("Marco Bassi");
        let new = person("Marco B.");
        let doubt = ask(
            &mut library,
            DoubtKind::SamePerson,
            vec![
                DoubtOption {
                    key: format!("person:{known}"),
                    changes: vec![proposed(
                        Operation::Merge,
                        TargetKind::Person,
                        Some(new),
                        json!({"merged_into_id": known.to_string()}),
                    )],
                },
                DoubtOption {
                    key: "no".into(),
                    changes: vec![],
                },
            ],
            vec![],
        );
        let card = &cards(&library).unwrap()[0];
        assert_eq!(card.kind, "samePerson");
        assert_eq!(card.subject.text.as_deref(), Some("Marco B."));
        assert_eq!(card.subject.other.as_deref(), Some("Marco Bassi"));
        assert_eq!(card.options[0].person.as_deref(), Some("Marco Bassi"));
        assert_eq!(card.options[1].person, None);
        assert!(card.source.is_none());

        answer(&mut library, doubt.id, &format!("person:{known}"), None).unwrap();
        assert_eq!(library.person(new).unwrap().merged_into_id, Some(known));
    }

    #[test]
    fn the_new_doubts_notification_says_how_many_and_where_from() {
        let en = Localizer::new(&["en"], crate::CATALOGS).unwrap();
        let (title, body) = notification_text(&en, 1, Some("Weekly sync".into()));
        assert_eq!(title, "The curator has a doubt");
        assert!(body.contains("Weekly sync"), "{body}");
        let it = Localizer::new(&["it"], crate::CATALOGS).unwrap();
        let (title, body) = notification_text(&it, 3, None);
        assert_eq!(title, "Il curatore ha 3 dubbi");
        assert_eq!(body, "Rispondi in Dubbi, una carta alla volta.");
    }

    #[test]
    fn item_cards_tell_a_new_item_from_an_update() {
        let (_dir, mut library) = open();
        let decision = library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "decision", "text": "Release in January"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        ask(
            &mut library,
            DoubtKind::Item,
            yes_no(vec![proposed(
                Operation::Create,
                TargetKind::Item,
                Some(Id::now_v7()),
                json!({"kind": "action", "text": "Send the keys"}),
            )]),
            vec![],
        );
        ask(
            &mut library,
            DoubtKind::Item,
            yes_no(vec![proposed(
                Operation::Update,
                TargetKind::Item,
                Some(decision),
                json!({"text": "Release in February"}),
            )]),
            vec![],
        );
        let cards = cards(&library).unwrap();
        assert_eq!(cards[0].subject.text.as_deref(), Some("Send the keys"));
        assert_eq!(cards[0].subject.item_kind, Some("action"));
        assert!(!cards[0].subject.updates);
        assert!(cards[1].subject.updates);
        assert_eq!(
            cards[1].subject.text.as_deref(),
            Some("Release in February")
        );
        assert_eq!(
            cards[1].subject.other.as_deref(),
            Some("Release in January")
        );
        assert_eq!(cards[1].subject.item_kind, Some("decision"));
    }
}
