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
use trama_core::knowledge::edits::{clean_name, valid_icon};
use trama_core::knowledge::views::{CitationView as CitationPayload, Citations, kind_str};
use trama_core::storage::{
    Doubt, DoubtAnswer, DoubtKind, DoubtOption, DoubtState, Evidence, Id, Job, JobKind, JobState,
    Library, Operation, OtherAnswer, ProjectColor, ProjectOverrides, ProposedChange, StorageError,
};

use crate::jobs::Core;
use crate::knowledge::{live_person, live_project, parse_id, storage_error};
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

/// One of two projects that may be the same (`same_project`), with the quotes from its
/// sources.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSidePayload {
    pub id: String,
    #[serde(flatten)]
    pub project: ProposedProjectPayload,
    pub quotes: Vec<CitationPayload>,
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
    /// For two projects that may be the same: the one that would be merged, then the one
    /// it would be merged into.
    pub projects: Vec<ProjectSidePayload>,
    /// For an action: the maintenance pass asks because nobody mentions it any more (is it
    /// still open?), rather than because a source says it is done.
    pub stale: bool,
    /// For a stale action: when the newest source quoting it happened.
    pub quiet_since: Option<i64>,
    /// The people or projects the picker of another answer (#148) leaves out: those the
    /// question is about, and the projects the source already belongs to.
    pub excluded: Vec<String>,
    /// The projects the picker starts with ticked: for an assignment, the proposed one, so
    /// "it belongs to both" is one more tick.
    pub preselected: Vec<String>,
}

/// One answer on a card.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoubtOptionPayload {
    /// `yes`, `no`, `person:<id>`, `project:<id>`, or for a stale action `open`, `done`
    /// and `dropped`.
    pub key: String,
    /// For `person:<id>`: their name.
    pub person: Option<String>,
    /// For `project:<id>`: its name.
    pub project: Option<String>,
}

/// A card of the Doubts screen.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DoubtCardPayload {
    pub id: String,
    /// `newProject`, `assignment`, `samePerson`, `sameProject`, `item`, `closeAction` or
    /// `replaceDecision`.
    pub kind: &'static str,
    /// `open` or `skipped`.
    pub state: &'static str,
    pub created_at: i64,
    pub confidence: Option<f64>,
    pub source: Option<SourcePayload>,
    /// Why the curator has a doubt: the quotes, with their moment or passage.
    pub quotes: Vec<CitationPayload>,
    /// The sources of the quotes, which may be several for a doubt of the maintenance
    /// pass.
    pub sources: Vec<SourcePayload>,
    /// The key of the option the curator proposes.
    pub proposal: String,
    pub options: Vec<DoubtOptionPayload>,
    pub subject: DoubtSubjectPayload,
}

/// Another person or project than those proposed (#148): existing ones and a new one.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherAnswerPayload {
    #[serde(default)]
    pub ids: Vec<String>,
    pub new_name: Option<String>,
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
        DoubtKind::SameProject => "sameProject",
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

/// The projects a source belongs to, merges followed.
fn source_projects(library: &Library, source_id: &str) -> Vec<Id> {
    let Ok(source) = Id::parse_str(source_id) else {
        return Vec::new();
    };
    library
        .assignments(source)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| library.project_root(a.project_id).ok())
        .collect()
}

/// The two projects of a `same_project` doubt, each with the quotes from its own
/// sources.
fn project_sides(
    library: &Library,
    change: &ProposedChange,
    quotes: &[CitationPayload],
) -> Vec<ProjectSidePayload> {
    let (Some(merged), Some(into)) = (change.target_id, id_of(change, "merged_into_id")) else {
        return Vec::new();
    };
    let mut sides = Vec::new();
    for id in [merged, into] {
        let Some(project) = project_preview(library, id) else {
            return Vec::new();
        };
        sides.push(ProjectSidePayload {
            id: id.to_string(),
            project,
            quotes: Vec::new(),
        });
    }
    for quote in quotes {
        let projects = source_projects(library, &quote.source_id);
        if let Some(side) = [merged, into].iter().position(|id| projects.contains(id)) {
            sides[side].quotes.push(quote.clone());
        }
    }
    sides
}

fn subject(
    library: &Library,
    doubt: &Doubt,
    quotes: &[CitationPayload],
    sources: &[SourcePayload],
) -> DoubtSubjectPayload {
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
        DoubtKind::SameProject => {
            subject.projects = project_sides(library, change, quotes);
            subject.text = subject.projects.first().map(|p| p.project.name.clone());
            subject.other = subject.projects.get(1).map(|p| p.project.name.clone());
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
            subject.stale = doubt.curation_id.is_none();
            if subject.stale {
                subject.quiet_since = sources.iter().map(|s| s.occurred_at).max();
            } else {
                subject.other = first(doubt, "no").and_then(|own| text_of(own, "text"));
            }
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

/// What the picker of another answer leaves out (#148): the people or projects the
/// options name (merges followed), and for an assignment or a new project the projects
/// the source already belongs to.
/// The proposed project of an assignment, as the picker starts with it ticked.
fn preselected(library: &Library, doubt: &Doubt) -> Vec<String> {
    if doubt.kind != DoubtKind::Assignment {
        return Vec::new();
    }
    doubt
        .question
        .options
        .iter()
        .find(|option| option.key == doubt.question.proposal)
        .and_then(|option| option.changes.first())
        .and_then(|change| id_of(change, "project_id"))
        .and_then(|id| library.project_root(id).ok())
        .map(|id| vec![id.to_string()])
        .unwrap_or_default()
}

fn excluded(library: &Library, doubt: &Doubt, source_id: Option<&str>) -> Vec<String> {
    let mut ids: Vec<Id> = Vec::new();
    let mut add = |id: Id| {
        if !ids.contains(&id) {
            ids.push(id);
        }
    };
    let person = |id: Id| library.person_root(id).ok();
    let project = |id: Id| library.project_root(id).ok();
    for change in doubt.question.options.iter().flat_map(|o| &o.changes) {
        match doubt.kind {
            DoubtKind::SamePerson => {
                for id in [change.target_id, id_of(change, "merged_into_id")]
                    .into_iter()
                    .flatten()
                {
                    person(id).into_iter().for_each(&mut add);
                }
            }
            DoubtKind::SameProject => {
                for id in [change.target_id, id_of(change, "merged_into_id")]
                    .into_iter()
                    .flatten()
                {
                    project(id).into_iter().for_each(&mut add);
                }
            }
            _ => {}
        }
    }
    if matches!(doubt.kind, DoubtKind::Assignment | DoubtKind::NewProject)
        && let Some(source) = source_id
    {
        source_projects(library, source)
            .into_iter()
            .for_each(&mut add);
    }
    ids.iter().map(Id::to_string).collect()
}

fn option_payload(library: &Library, option: &DoubtOption) -> DoubtOptionPayload {
    let person = option
        .key
        .strip_prefix("person:")
        .and_then(|id| Id::parse_str(id).ok())
        .and_then(|id| person_name(library, id));
    let project = option
        .key
        .strip_prefix("project:")
        .and_then(|id| Id::parse_str(id).ok())
        .and_then(|id| project_preview(library, id))
        .map(|project| project.name);
    DoubtOptionPayload {
        key: option.key.clone(),
        person,
        project,
    }
}

fn card(library: &Library, doubt: &Doubt) -> Result<DoubtCardPayload, String> {
    let evidence: Vec<Evidence> = doubt
        .evidence
        .iter()
        .map(|quote| Evidence {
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
        .collect();
    let mut citations = Citations::new();
    citations.read(library, &evidence).map_err(storage_error)?;
    let quotes: Vec<CitationPayload> = evidence
        .iter()
        .filter_map(|quote| citations.citation(quote))
        .collect();
    let source = match library.doubt_source(doubt).map_err(storage_error)? {
        Some(id) => library
            .source_items(&[id])
            .map_err(storage_error)?
            .first()
            .map(source_payload),
        None => None,
    };
    let mut ids: Vec<Id> = Vec::new();
    for quote in &quotes {
        if let Ok(id) = Id::parse_str(&quote.source_id)
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    let sources: Vec<SourcePayload> = library
        .source_items(&ids)
        .map_err(storage_error)?
        .iter()
        .map(source_payload)
        .collect();
    let mut subject = subject(library, doubt, &quotes, &sources);
    subject.excluded = excluded(library, doubt, source.as_ref().map(|s| s.id.as_str()));
    subject.preselected = preselected(library, doubt);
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
        sources,
        proposal: doubt.question.proposal.clone(),
        options: doubt
            .question
            .options
            .iter()
            .map(|option| option_payload(library, option))
            .collect(),
        subject,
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

/// The records of an answer naming another person or project: the ids parsed, a new name
/// cleaned.
fn other_answer(payload: OtherAnswerPayload) -> Result<OtherAnswer, String> {
    let ids = payload
        .ids
        .iter()
        .map(|id| parse_id(id))
        .collect::<Result<Vec<_>, _>>()?;
    let new_name = match payload.new_name {
        Some(name) => {
            let name = clean_name(&name);
            if name.is_empty() {
                return Err("empty_name".to_owned());
            }
            Some(name)
        }
        None => None,
    };
    Ok(OtherAnswer {
        ids,
        new_name,
        created_id: None,
    })
}

/// Answers a doubt with one of its options; for a new project, maybe with another name,
/// icon or colour. The option `other` names other people or projects (#148).
pub fn answer(
    library: &mut Library,
    id: Id,
    option: &str,
    project: Option<ProjectOverridesPayload>,
    other: Option<OtherAnswerPayload>,
) -> Result<(), String> {
    let project = project.map(overrides).transpose()?;
    let other = other.map(other_answer).transpose()?;
    library
        .answer_doubt(
            id,
            DoubtAnswer {
                option: option.to_owned(),
                project,
                other,
            },
        )
        .map_err(answer_error)
        .map(drop)
}

/// The card is out of date: the doubt was answered, no longer applies, or a record chosen
/// is gone. The window reads the doubts again rather than asking to try again.
pub const DOUBT_CHANGED: &str = "doubt_changed";
/// The name of a new person or project is someone's already (#148).
pub const NAME_TAKEN: &str = "name_taken";

fn answer_error(err: StorageError) -> String {
    match err {
        StorageError::Invalid(
            trama_core::storage::DOUBT_ALREADY_ANSWERED
            | trama_core::storage::DOUBT_NO_LONGER_APPLIES
            | trama_core::storage::CHOSEN_RECORD_REMOVED,
        ) => DOUBT_CHANGED.to_owned(),
        StorageError::Invalid(trama_core::storage::NAME_TAKEN) => NAME_TAKEN.to_owned(),
        err => storage_error(err),
    }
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
    other: Option<OtherAnswerPayload>,
) -> Result<(), String> {
    answer(
        &mut lock(&core.library),
        parse_id(&id)?,
        &option,
        project,
        other,
    )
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

/// Whether a job change may have asked doubts: a run of the curator or a maintenance pass
/// that ended.
fn may_ask(job: &Job) -> bool {
    matches!(job.kind, JobKind::Curate | JobKind::Maintain)
        && matches!(job.state, JobState::Done | JobState::Failed)
}

/// Sends the count of doubts waiting once it is read; a read that failed sends nothing,
/// so whoever shows the count keeps the last one rather than saying there are none.
fn publish_count(waiting: trama_core::storage::Result<u32>, send: impl FnOnce(u32)) {
    match waiting {
        Ok(count) => send(count),
        Err(err) => {
            trama_core::diagnostic!("WARN", "cannot read the doubt count: {}", err.code());
        }
    }
}

/// Called for every job change: when a run of the curator or a maintenance pass ends,
/// tells the frontend how many doubts are waiting and, if a run asked new ones while the
/// window is in the background, shows a notification (unless turned off in Settings).
pub fn on_job<R: Runtime>(app: &AppHandle<R>, job: &Job) {
    if !may_ask(job) {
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
            let waiting = library.pending_doubt_count();
            let new = library.open_doubts_of_job(job_id).unwrap_or(0);
            let title = source_id
                .and_then(|id| library.source(id).ok())
                .map(|source| source.title)
                .filter(|title| !title.is_empty());
            (waiting, new, title)
        };
        publish_count(waiting, |count| {
            if app.emit(DOUBTS_EVENT, count).is_err() {
                trama_core::diagnostic!("WARN", "cannot send the doubt count to the frontend");
            }
        });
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
        if app
            .notification()
            .builder()
            .title(heading)
            .body(body)
            .show()
            .is_err()
        {
            trama_core::diagnostic!("WARN", "cannot show the doubts notification");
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

    #[test]
    fn a_failed_read_preserves_the_last_published_doubt_count() {
        let mut shown = 3;
        let failed = Err(trama_core::storage::StorageError::Invalid("test error"));
        publish_count(failed, |n| shown = n);
        assert_eq!(shown, 3);
        publish_count(Ok(0), |n| shown = n);
        assert_eq!(shown, 0);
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
            answer(&mut library, doubt.id, "yes", Some(bad), None).unwrap_err(),
            "empty_name"
        );
        let bad = ProjectOverridesPayload {
            color: Some("teal".into()),
            ..Default::default()
        };
        assert_eq!(
            answer(&mut library, doubt.id, "yes", Some(bad), None).unwrap_err(),
            "invalid_color"
        );

        let but = ProjectOverridesPayload {
            name: Some("  Orion  Platform ".into()),
            icon: Some("rocket-launch".into()),
            color: Some("pc4".into()),
        };
        answer(&mut library, doubt.id, "yes", Some(but), None).unwrap();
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
        answer(&mut library, doubt.id, "yes", None, None).unwrap();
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

        let mut excluded = card.subject.excluded.clone();
        excluded.sort();
        let mut both = vec![new.to_string(), known.to_string()];
        both.sort();
        assert_eq!(excluded, both, "the picker leaves out both people");

        answer(
            &mut library,
            doubt.id,
            &format!("person:{known}"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(library.person(new).unwrap().merged_into_id, Some(known));
    }

    #[test]
    fn someone_else_answers_with_another_person_or_a_new_one() {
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
        let other = person("Marco Rossi");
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
        let blank = OtherAnswerPayload {
            ids: vec![],
            new_name: Some("  ".into()),
        };
        assert_eq!(
            answer(&mut library, doubt.id, "other", None, Some(blank)).unwrap_err(),
            "empty_name"
        );
        let bad = OtherAnswerPayload {
            ids: vec!["nope".into()],
            new_name: None,
        };
        assert_eq!(
            answer(&mut library, doubt.id, "other", None, Some(bad)).unwrap_err(),
            "invalid_id"
        );
        let rossi = OtherAnswerPayload {
            ids: vec![other.to_string()],
            new_name: None,
        };
        answer(&mut library, doubt.id, "other", None, Some(rossi)).unwrap();
        assert_eq!(library.person(new).unwrap().merged_into_id, Some(other));
        assert_eq!(library.person(other).unwrap().aliases, ["Marco B."]);
        assert!(cards(&library).unwrap().is_empty());
    }

    #[test]
    fn an_assignment_card_ticks_the_proposed_project_and_leaves_out_the_sources_own() {
        let (_dir, mut library) = open();
        let mut project = |name: &str| {
            library
                .apply_change(NewChange::create(
                    Actor::User,
                    TargetKind::Project,
                    fields(json!({"name": name})),
                ))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let orion = project("Orion");
        let vega = project("Vega");
        let lyra = project("Lyra");
        let gone = project("Gone");
        let quote = quoted_note(&mut library, vega, "Send the slides to the client.");
        let source = library
            .doubt_source(&Doubt {
                id: Id::nil(),
                kind: DoubtKind::Assignment,
                curation_id: None,
                question: DoubtQuestion {
                    proposal: "yes".into(),
                    confidence: None,
                    options: vec![],
                },
                evidence: vec![quote.clone()],
                state: DoubtState::Open,
                answer: None,
                created_at: 0,
                answered_at: None,
            })
            .unwrap()
            .unwrap();
        let doubt = ask(
            &mut library,
            DoubtKind::Assignment,
            yes_no(vec![proposed(
                Operation::Assign,
                TargetKind::Assignment,
                None,
                json!({"source_id": source.to_string(), "project_id": orion.to_string()}),
            )]),
            vec![quote],
        );
        let card = &cards(&library).unwrap()[0];
        // The proposed project is offered, ticked: "it belongs to both" is one more tick.
        assert_eq!(card.subject.excluded, vec![vega.to_string()]);
        assert_eq!(card.subject.preselected, vec![orion.to_string()]);

        // A name somebody has is refused with its own code; so is a chosen project gone.
        let taken = OtherAnswerPayload {
            ids: vec![],
            new_name: Some("lyra".into()),
        };
        assert_eq!(
            answer(&mut library, doubt.id, "other", None, Some(taken)),
            Err(NAME_TAKEN.to_owned())
        );
        library
            .apply_change(NewChange::remove(Actor::User, TargetKind::Project, gone))
            .unwrap();
        let removed = OtherAnswerPayload {
            ids: vec![gone.to_string()],
            new_name: None,
        };
        assert_eq!(
            answer(&mut library, doubt.id, "other", None, Some(removed)),
            Err(DOUBT_CHANGED.to_owned())
        );

        let more = OtherAnswerPayload {
            ids: vec![orion.to_string(), lyra.to_string()],
            new_name: Some("Client portal".into()),
        };
        answer(&mut library, doubt.id, "other", None, Some(more)).unwrap();
        let names: Vec<String> = library
            .assignments(source)
            .unwrap()
            .iter()
            .filter(|a| a.removed_at.is_none())
            .map(|a| library.project(a.project_id).unwrap().name)
            .collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names.contains(&"Orion".to_owned()));
        assert!(names.contains(&"Client portal".to_owned()));
        assert!(names.contains(&"Lyra".to_owned()));
        // Answered: answering again says the card is out of date.
        assert_eq!(
            answer(&mut library, doubt.id, "no", None, None),
            Err(DOUBT_CHANGED.to_owned())
        );
    }

    /// A note assigned to a project, and a quote of its whole text.
    fn quoted_note(library: &mut Library, project: Id, text: &str) -> NewEvidence {
        let source = library.create_note("Weekly", text).unwrap();
        library
            .apply_change(NewChange::assign(Actor::User, source.id, project, None))
            .unwrap();
        let version = library.current_version(source.id).unwrap().unwrap();
        NewEvidence {
            role: EvidenceRole::Opened,
            version_id: version.id,
            segment_id: None,
            recording_note_id: None,
            char_start: Some(0),
            char_end: Some(u32::try_from(text.chars().count()).unwrap()),
            quote: text.into(),
        }
    }

    #[test]
    fn same_project_cards_show_both_projects_with_their_quotes() {
        let (_dir, mut library) = open();
        let mut project = |name: &str, description: &str| {
            library
                .apply_change(NewChange::create(
                    Actor::User,
                    TargetKind::Project,
                    fields(json!({"name": name, "description": description, "icon": "compass", "color": "pc3"})),
                ))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let orsa = project("Orsa", "The mobile app");
        let orsa_app = project("Orsa app", "");
        let first = quoted_note(&mut library, orsa_app, "Orsa app goes to beta in March.");
        let second = quoted_note(&mut library, orsa, "Orsa needs the login screens.");
        let doubt = ask(
            &mut library,
            DoubtKind::SameProject,
            vec![
                DoubtOption {
                    key: format!("project:{orsa}"),
                    changes: vec![proposed(
                        Operation::Merge,
                        TargetKind::Project,
                        Some(orsa_app),
                        json!({"merged_into_id": orsa.to_string()}),
                    )],
                },
                DoubtOption {
                    key: "no".into(),
                    changes: vec![],
                },
            ],
            vec![first, second],
        );
        let card = &cards(&library).unwrap()[0];
        assert_eq!(card.kind, "sameProject");
        assert_eq!(card.subject.text.as_deref(), Some("Orsa app"));
        assert_eq!(card.subject.other.as_deref(), Some("Orsa"));
        let sides = &card.subject.projects;
        assert_eq!(sides.len(), 2);
        assert_eq!(
            (sides[0].id.as_str(), sides[0].project.name.as_str()),
            (orsa_app.to_string().as_str(), "Orsa app")
        );
        assert_eq!(sides[1].project.description, "The mobile app");
        assert_eq!(sides[1].project.icon.as_deref(), Some("compass"));
        assert_eq!(sides[1].project.color.as_deref(), Some("pc3"));
        assert_eq!(sides[0].quotes[0].quote, "Orsa app goes to beta in March.");
        assert_eq!(sides[1].quotes[0].quote, "Orsa needs the login screens.");
        assert_eq!(card.options[0].project.as_deref(), Some("Orsa"));
        assert_eq!(card.options[1].project, None);
        // The quotes come from two sources: the card knows both.
        assert_eq!(card.sources.len(), 2);
        let json = serde_json::to_value(card).unwrap();
        assert_eq!(json["subject"]["projects"][1]["name"], "Orsa");
        assert_eq!(
            json["subject"]["projects"][1]["quotes"][0]["quote"],
            "Orsa needs the login screens."
        );

        answer(
            &mut library,
            doubt.id,
            &format!("project:{orsa}"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            library.project(orsa_app).unwrap().merged_into_id,
            Some(orsa)
        );
    }

    #[test]
    fn a_stale_action_card_asks_whether_it_is_still_open() {
        let (_dir, mut library) = open();
        let project = library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": "Orsa"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let action = library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Send the press kit"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let quote = quoted_note(&mut library, project, "I'll send the press kit.");
        let close = |state: &str| DoubtOption {
            key: state.into(),
            changes: vec![proposed(
                Operation::Close,
                TargetKind::Item,
                Some(action),
                json!({"state": state}),
            )],
        };
        let doubt = library
            .add_doubt(NewDoubt {
                kind: DoubtKind::CloseAction,
                curation_id: None,
                question: DoubtQuestion {
                    proposal: "done".into(),
                    confidence: Some(0.5),
                    options: vec![
                        DoubtOption {
                            key: "open".into(),
                            changes: vec![],
                        },
                        close("done"),
                        close("dropped"),
                    ],
                },
                evidence: vec![quote],
            })
            .unwrap();
        let card = &cards(&library).unwrap()[0];
        assert_eq!(card.kind, "closeAction");
        assert!(card.subject.stale);
        assert_eq!(card.subject.text.as_deref(), Some("Send the press kit"));
        assert_eq!(card.subject.quiet_since, Some(card.sources[0].occurred_at));
        assert_eq!(card.proposal, "done");

        answer(&mut library, doubt.id, "dropped", None, None).unwrap();
        assert_eq!(
            library.item(action).unwrap().item.state,
            trama_core::storage::ItemState::Dropped
        );
    }

    #[test]
    fn the_count_follows_curations_and_maintenance_passes_that_end() {
        let job = |kind, state, target_id| Job {
            id: Id::now_v7(),
            kind,
            target_id,
            state,
            attempts: 1,
            max_attempts: 3,
            run_after: 0,
            error_code: None,
            error_detail: None,
            created_at: 0,
            updated_at: 0,
            finished_at: None,
        };
        let source = Some(Id::now_v7());
        assert!(may_ask(&job(JobKind::Curate, JobState::Done, source)));
        assert!(may_ask(&job(JobKind::Maintain, JobState::Done, None)));
        assert!(may_ask(&job(JobKind::Maintain, JobState::Failed, None)));
        assert!(!may_ask(&job(JobKind::Maintain, JobState::Running, None)));
        assert!(!may_ask(&job(JobKind::Summarize, JobState::Done, source)));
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
