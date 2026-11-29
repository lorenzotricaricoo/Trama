//! The history of a page (the Cronologia drawer) and the user's own actions on its items:
//! closing an action by hand, and the notes for the curator (ADR 0009, "What the user can
//! do"). Every action is a change, so it shows in the history and can be undone.

use serde::Serialize;
use serde_json::Value;
use tauri::State;
use trama_core::jobs::lock;
use trama_core::storage::{
    Actor, Change, ChangeReason, ChangeState, Fields, Id, ItemKind, ItemState, Library, NewChange,
    Operation, TargetKind,
};

use crate::jobs::Core;
use crate::knowledge::{
    CitationPayload, Citations, applied_id, kind_str, live_person, live_project, parse_id,
    storage_error,
};
use crate::notes::{SourcePayload, source_payload};

/// Longest note for the curator kept, in characters.
const MAX_NOTE_CHARS: usize = 2_000;

/// One field a change changed, with its values as the drawer shows them: ids are read
/// as names, lists are joined.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFieldPayload {
    /// `text`, `state`, `owner`, `project`, `dueOn`, `decidedOn`, `name`, `role`, `icon`,
    /// `color`, `aliases`, `mergedInto`, `replacedBy` or `closedBy`.
    pub key: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A row of the history.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntryPayload {
    /// The change: undo it while `applied`, redo it once `undone`.
    pub id: String,
    pub at: i64,
    /// `curator` or `user`.
    pub actor: &'static str,
    /// `create`, `update`, `remove`, `merge`, `assign`, `unassign`, `close` or `note`.
    pub operation: &'static str,
    /// `project`, `person`, `item`, `assignment` or `curatorNote`.
    pub target_kind: &'static str,
    pub target_id: String,
    /// `applied` or `undone`.
    pub state: &'static str,
    /// What changed: the item's text, the project's or person's name, the note's text,
    /// or the title of the source assigned.
    pub subject: String,
    /// For an item, or a note about an item: the item's kind.
    pub item_kind: Option<&'static str>,
    /// For a note about an item: the item's text.
    pub about: Option<String>,
    pub fields: Vec<HistoryFieldPayload>,
    /// Where the curator read it: the first quote the change added.
    pub citation: Option<CitationPayload>,
    /// The source of that quote, of the curator's run, or of the assignment.
    pub source: Option<SourcePayload>,
    /// Applied by answering a doubt.
    pub from_doubt: bool,
    /// Why the curator made it when the source changed state, not by reading it:
    /// `sourceTrashed`, `sourceRestored`, `sourcePurged` or `sourceEdited`.
    pub reason: Option<&'static str>,
    /// For a change with a reason: the title of the source that caused it (or the start
    /// of its text), also while it is in the trash; `None` once it is deleted for good.
    pub reason_source: Option<String>,
}

const fn target_kind_str(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Project => "project",
        TargetKind::Person => "person",
        TargetKind::Item => "item",
        TargetKind::Assignment => "assignment",
        TargetKind::CuratorNote => "curatorNote",
    }
}

const fn reason_str(reason: ChangeReason) -> &'static str {
    match reason {
        ChangeReason::SourceTrashed => "sourceTrashed",
        ChangeReason::SourceRestored => "sourceRestored",
        ChangeReason::SourcePurged => "sourcePurged",
        ChangeReason::SourceEdited => "sourceEdited",
    }
}

/// The name of the source that caused a change with a reason, read even in the trash:
/// its title, else the start of its current text.
fn reason_source(library: &Library, change: &Change) -> Option<String> {
    change.reason?;
    let source = library.source(change.source_id?).ok()?;
    if !source.title.is_empty() {
        return Some(source.title);
    }
    let body = library.current_version(source.id).ok()??.body?;
    crate::notes::preview(&body)
}

/// Reads ids as names for the drawer.
struct Names<'a> {
    library: &'a Library,
}

impl Names<'_> {
    fn project(&self, id: &str) -> Option<String> {
        let id = Id::parse_str(id).ok()?;
        let project = self.library.project(id).ok()?;
        Some(project.name)
    }

    fn person(&self, id: &str) -> Option<String> {
        let id = Id::parse_str(id).ok()?;
        let person = self.library.person(id).ok()?;
        Some(person.name)
    }

    fn item(&self, id: &str) -> Option<String> {
        let id = Id::parse_str(id).ok()?;
        Some(self.library.item(id).ok()?.item.text)
    }

    /// A field value as text, or `None` when empty.
    fn value(&self, kind: TargetKind, key: &str, value: Option<&Value>) -> Option<String> {
        let value = value?;
        match value {
            Value::Null => None,
            Value::String(text) => match (kind, key) {
                (_, "owner_id") => self.person(text),
                (_, "project_id") => self.project(text),
                (TargetKind::Project, "merged_into_id") => self.project(text),
                (TargetKind::Person, "merged_into_id") => self.person(text),
                (_, "merged_into_id" | "replaced_by_id") => self.item(text),
                _ if text.is_empty() => None,
                _ => Some(text.clone()),
            },
            Value::Array(values) => {
                let names: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
                (!names.is_empty()).then(|| names.join(", "))
            }
            other => Some(other.to_string()),
        }
    }
}

/// The drawer's name for a stored field, or `None` for those it does not show.
fn field_key(key: &str) -> Option<&'static str> {
    Some(match key {
        "text" => "text",
        "state" => "state",
        "owner_id" => "owner",
        "project_id" => "project",
        "due_on" => "dueOn",
        "decided_on" => "decidedOn",
        "name" => "name",
        "role" => "role",
        "description" => "description",
        "icon" => "icon",
        "color" => "color",
        "aliases" => "aliases",
        "merged_into_id" => "mergedInto",
        "replaced_by_id" => "replacedBy",
        "closed_by" => "closedBy",
        _ => return None,
    })
}

fn fields_of(names: &Names<'_>, change: &Change) -> Vec<HistoryFieldPayload> {
    // A creation or a new note reads "added": the subject says what.
    if change.before.is_none() || change.operation == Operation::Note {
        return Vec::new();
    }
    let before = change.before.clone().unwrap_or_default();
    change
        .after
        .iter()
        .filter_map(|(key, after)| {
            let shown = field_key(key)?;
            Some(HistoryFieldPayload {
                key: shown,
                before: names.value(change.target_kind, key, before.get(key)),
                after: names.value(change.target_kind, key, Some(after)),
            })
        })
        .collect()
}

/// One row of the history.
fn entry(
    library: &Library,
    citations: &mut Citations<'_>,
    change: &Change,
) -> Result<HistoryEntryPayload, String> {
    let names = Names { library };
    let mut item_kind = None;
    let mut about = None;
    let mut source_id: Option<Id> = None;
    let subject = match change.target_kind {
        TargetKind::Project => library
            .project(change.target_id)
            .map(|project| project.name)
            .unwrap_or_default(),
        TargetKind::Person => library
            .person(change.target_id)
            .map(|person| person.name)
            .unwrap_or_default(),
        TargetKind::Item => match library.item(change.target_id) {
            Ok(entry) => {
                item_kind = Some(kind_str(entry.item.kind));
                entry.item.text
            }
            Err(_) => String::new(),
        },
        TargetKind::Assignment => match library.assignment(change.target_id) {
            Ok(assignment) => {
                source_id = Some(assignment.source_id);
                String::new()
            }
            Err(_) => String::new(),
        },
        TargetKind::CuratorNote => match library.curator_note(change.target_id) {
            Ok(note) => {
                if note.target_kind == TargetKind::Item
                    && let Ok(entry) = library.item(note.target_id)
                {
                    item_kind = Some(kind_str(entry.item.kind));
                    about = Some(entry.item.text);
                }
                // An edit or a removal shows the text it changed; a new note, its text.
                change
                    .after
                    .get("text")
                    .and_then(Value::as_str)
                    .map_or(note.text, str::to_owned)
            }
            Err(_) => String::new(),
        },
    };

    let quotes = library.change_evidence(change.id).map_err(storage_error)?;
    let citation = quotes.iter().find_map(|quote| citations.citation(quote));
    if let Some(citation) = &citation {
        source_id = parse_id(&citation.source_id).ok();
    } else if source_id.is_none()
        && let Some(curation) = change.curation_id
        && let Ok(curation) = library.curation(curation)
    {
        source_id = citations.source_of(curation.version_id);
    }
    let source = match source_id {
        Some(id) => library
            .source_items(&[id])
            .map_err(storage_error)?
            .first()
            .map(source_payload),
        None => None,
    };
    let subject = match (&source, change.target_kind) {
        (Some(source), TargetKind::Assignment) => {
            if source.title.is_empty() {
                source.preview.clone().unwrap_or_default()
            } else {
                source.title.clone()
            }
        }
        _ => subject,
    };

    Ok(HistoryEntryPayload {
        id: change.id.to_string(),
        at: change.at,
        actor: change.actor.as_str(),
        operation: change.operation.as_str(),
        target_kind: target_kind_str(change.target_kind),
        target_id: change.target_id.to_string(),
        state: match change.state {
            ChangeState::Applied => "applied",
            ChangeState::Undone => "undone",
        },
        subject,
        item_kind,
        about,
        fields: fields_of(&names, change),
        // A citation to a source in the trash is not shown.
        citation: citation.filter(|_| source.is_some()),
        source,
        from_doubt: change.doubt_id.is_some(),
        reason: change.reason.map(reason_str),
        reason_source: reason_source(library, change),
    })
}

pub(crate) fn entries(
    library: &Library,
    changes: &[Change],
) -> Result<Vec<HistoryEntryPayload>, String> {
    let mut citations = Citations::new(library);
    changes
        .iter()
        .map(|change| entry(library, &mut citations, change))
        .collect()
}

/// The history of a project page, newest first. A merged project reads as the one it
/// went into.
pub fn project_history(library: &Library, id: Id) -> Result<Vec<HistoryEntryPayload>, String> {
    let project = live_project(library, id)?.ok_or_else(|| "project_not_found".to_owned())?;
    let changes = library.project_history(project.id).map_err(storage_error)?;
    entries(library, &changes)
}

/// The history of a person page, newest first.
pub fn person_history(library: &Library, id: Id) -> Result<Vec<HistoryEntryPayload>, String> {
    let person = live_person(library, id)?.ok_or_else(|| "person_not_found".to_owned())?;
    let changes = library.person_history(person.id).map_err(storage_error)?;
    entries(library, &changes)
}

/// Redoes a change that was undone, and what its undo took away.
pub fn redo(library: &mut Library, change_id: Id) -> Result<(), String> {
    library
        .redo_change(change_id)
        .map(|_| ())
        .map_err(storage_error)
}

/// Closes an action by hand (`closed by you`), or opens it again. Returns the change to
/// undo, or `None` when it already was in that state.
pub fn close_action(library: &mut Library, id: Id, closed: bool) -> Result<Option<String>, String> {
    let item = library.item(id).map_err(storage_error)?.item;
    if item.kind != ItemKind::Action || item.removed_at.is_some() || item.merged_into_id.is_some() {
        return Err("action_not_found".to_owned());
    }
    let is_open = item.state == ItemState::Open;
    if closed != is_open {
        return Ok(None);
    }
    let change = if closed {
        NewChange::close(Actor::User, id, ItemState::Done)
    } else {
        let mut fields = Fields::new();
        fields.insert("state".into(), ItemState::Open.as_str().into());
        fields.insert("closed_by".into(), Value::Null);
        NewChange::update(Actor::User, TargetKind::Item, id, fields)
    };
    let outcome = library.apply_change(change).map_err(storage_error)?;
    Ok(applied_id(outcome))
}

/// A note as the user typed it: without surrounding spaces, at most [`MAX_NOTE_CHARS`].
fn clean_note(text: &str) -> Result<String, String> {
    let text: String = text.trim().chars().take(MAX_NOTE_CHARS).collect();
    if text.is_empty() {
        return Err("empty_note".to_owned());
    }
    Ok(text)
}

fn note_target(kind: &str) -> Result<TargetKind, String> {
    match kind {
        "project" => Ok(TargetKind::Project),
        "person" => Ok(TargetKind::Person),
        "item" => Ok(TargetKind::Item),
        _ => Err("invalid_target".to_owned()),
    }
}

/// Writes a note for the curator about a project, a person or an item. Returns the change
/// to undo.
pub fn add_note(
    library: &mut Library,
    kind: TargetKind,
    id: Id,
    text: &str,
) -> Result<String, String> {
    let exists = match kind {
        TargetKind::Project => live_project(library, id)?.is_some(),
        TargetKind::Person => live_person(library, id)?.is_some(),
        TargetKind::Item => library
            .item(id)
            .is_ok_and(|entry| entry.item.removed_at.is_none()),
        _ => false,
    };
    if !exists {
        return Err("target_not_found".to_owned());
    }
    let text = clean_note(text)?;
    library
        .apply_change(NewChange::note(kind, id, &text))
        .map_err(storage_error)?
        .applied()
        .map(|change| change.id.to_string())
        .ok_or_else(|| "nothing_to_change".to_owned())
}

fn live_note(library: &Library, id: Id) -> Result<(), String> {
    let note = library.curator_note(id).map_err(storage_error)?;
    if note.removed_at.is_some() {
        return Err("note_not_found".to_owned());
    }
    Ok(())
}

/// Changes the text of a note. Returns the change to undo, or `None` when the text is the
/// same.
pub fn edit_note(library: &mut Library, id: Id, text: &str) -> Result<Option<String>, String> {
    live_note(library, id)?;
    let mut fields = Fields::new();
    fields.insert("text".into(), clean_note(text)?.into());
    let outcome = library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::CuratorNote,
            id,
            fields,
        ))
        .map_err(storage_error)?;
    Ok(applied_id(outcome))
}

/// Removes a note. Returns the change to undo.
pub fn remove_note(library: &mut Library, id: Id) -> Result<String, String> {
    live_note(library, id)?;
    library
        .apply_change(NewChange::remove(Actor::User, TargetKind::CuratorNote, id))
        .map_err(storage_error)?
        .applied()
        .map(|change| change.id.to_string())
        .ok_or_else(|| "nothing_to_change".to_owned())
}

/// The history of a project page.
#[tauri::command]
pub fn get_project_history(
    core: State<'_, Core>,
    id: String,
) -> Result<Vec<HistoryEntryPayload>, String> {
    project_history(&lock(&core.library), parse_id(&id)?)
}

/// The history of a person page.
#[tauri::command]
pub fn get_person_history(
    core: State<'_, Core>,
    id: String,
) -> Result<Vec<HistoryEntryPayload>, String> {
    person_history(&lock(&core.library), parse_id(&id)?)
}

/// Redoes an undone change (from the history, or the *Redo* of a notice).
#[tauri::command]
pub fn redo_change(core: State<'_, Core>, change_id: String) -> Result<(), String> {
    redo(&mut lock(&core.library), parse_id(&change_id)?)
}

/// Closes an action by hand, or opens it again; returns the change to undo.
#[tauri::command]
pub fn set_action_closed(
    core: State<'_, Core>,
    id: String,
    closed: bool,
) -> Result<Option<String>, String> {
    close_action(&mut lock(&core.library), parse_id(&id)?, closed)
}

/// Writes a note for the curator; returns the change to undo.
#[tauri::command]
pub fn add_curator_note(
    core: State<'_, Core>,
    target_kind: String,
    target_id: String,
    text: String,
) -> Result<String, String> {
    add_note(
        &mut lock(&core.library),
        note_target(&target_kind)?,
        parse_id(&target_id)?,
        &text,
    )
}

/// Changes the text of a note for the curator; returns the change to undo.
#[tauri::command]
pub fn edit_curator_note(
    core: State<'_, Core>,
    id: String,
    text: String,
) -> Result<Option<String>, String> {
    edit_note(&mut lock(&core.library), parse_id(&id)?, &text)
}

/// Removes a note for the curator; returns the change to undo.
#[tauri::command]
pub fn remove_curator_note(core: State<'_, Core>, id: String) -> Result<String, String> {
    remove_note(&mut lock(&core.library), parse_id(&id)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{person_page, project_page};
    use serde_json::json;
    use trama_core::storage::{EvidenceRole, NewEvidence};

    fn fields(value: Value) -> Fields {
        match value {
            Value::Object(map) => map,
            _ => panic!("fields are an object"),
        }
    }

    fn create(library: &mut Library, actor: Actor, kind: TargetKind, values: Value) -> Id {
        library
            .apply_change(NewChange::create(actor, kind, fields(values)))
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    }

    fn open() -> (tempfile::TempDir, Library) {
        let dir = tempfile::TempDir::new().unwrap();
        let library = Library::open(dir.path()).unwrap();
        (dir, library)
    }

    #[test]
    fn closing_an_action_by_hand_shows_in_the_history_and_can_be_undone() {
        let (_dir, mut library) = open();
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        let action = create(
            &mut library,
            Actor::Curator,
            TargetKind::Item,
            json!({"kind": "action", "text": "Send the keys", "project_id": atlas.to_string()}),
        );

        let change = close_action(&mut library, action, true).unwrap().unwrap();
        let page = project_page(&library, atlas).unwrap();
        assert_eq!(page.items[0].state, "done");
        assert_eq!(page.items[0].closed_by, Some("user"));
        // Already closed: nothing to do.
        assert_eq!(close_action(&mut library, action, true).unwrap(), None);

        let history = project_history(&library, atlas).unwrap();
        assert_eq!(page.history as usize, history.len());
        let row = &history[0];
        assert_eq!(row.id, change);
        assert_eq!(row.actor, "user");
        assert_eq!(row.operation, "close");
        assert_eq!(row.subject, "Send the keys");
        assert_eq!(row.item_kind, Some("action"));
        assert_eq!(history[1].actor, "curator");
        assert_eq!(history[1].operation, "create");

        crate::knowledge::undo(&mut library, parse_id(&change).unwrap()).unwrap();
        let history = project_history(&library, atlas).unwrap();
        assert_eq!(history[0].state, "undone");
        assert_eq!(
            project_page(&library, atlas).unwrap().items[0].state,
            "open"
        );

        redo(&mut library, parse_id(&change).unwrap()).unwrap();
        assert_eq!(
            project_page(&library, atlas).unwrap().items[0].state,
            "done"
        );
    }

    #[test]
    fn reopening_an_action_clears_who_closed_it() {
        let (_dir, mut library) = open();
        let action = create(
            &mut library,
            Actor::Curator,
            TargetKind::Item,
            json!({"kind": "action", "text": "Send the keys"}),
        );
        library
            .apply_change(NewChange::close(Actor::Curator, action, ItemState::Done))
            .unwrap();
        let change = close_action(&mut library, action, false).unwrap();
        assert!(change.is_some());
        let item = library.item(action).unwrap().item;
        assert_eq!(item.state, ItemState::Open);
        assert_eq!(item.closed_by, None);
    }

    #[test]
    fn only_actions_can_be_closed() {
        let (_dir, mut library) = open();
        let decision = create(
            &mut library,
            Actor::Curator,
            TargetKind::Item,
            json!({"kind": "decision", "text": "OAuth"}),
        );
        assert_eq!(
            close_action(&mut library, decision, true),
            Err("action_not_found".to_owned())
        );
    }

    #[test]
    fn notes_for_the_curator_are_written_edited_and_removed_as_changes() {
        let (_dir, mut library) = open();
        let giulia = create(
            &mut library,
            Actor::Curator,
            TargetKind::Person,
            json!({"name": "Giulia"}),
        );
        let action = create(
            &mut library,
            Actor::Curator,
            TargetKind::Item,
            json!({"kind": "action", "text": "Send the keys", "owner_id": giulia.to_string()}),
        );
        assert_eq!(
            add_note(&mut library, TargetKind::Person, giulia, "   "),
            Err("empty_note".to_owned())
        );
        add_note(&mut library, TargetKind::Person, giulia, "  Works at Acme ").unwrap();
        add_note(
            &mut library,
            TargetKind::Item,
            action,
            "Due after the audit",
        )
        .unwrap();

        let page = person_page(&library, giulia).unwrap();
        assert_eq!(page.notes.len(), 2);
        assert_eq!(page.notes[0].text, "Works at Acme");
        assert_eq!(page.notes[0].target_kind, "person");
        assert_eq!(page.notes[1].target_kind, "item");
        assert_eq!(page.notes[1].target_id, action.to_string());

        let note = parse_id(&page.notes[0].id).unwrap();
        assert_eq!(
            edit_note(&mut library, note, "Works at Acme").unwrap(),
            None
        );
        let edit = edit_note(&mut library, note, "Works at Acme, Milan")
            .unwrap()
            .unwrap();
        let history = person_history(&library, giulia).unwrap();
        let row = history.iter().find(|row| row.id == edit).unwrap();
        assert_eq!(row.target_kind, "curatorNote");
        assert_eq!(row.fields[0].key, "text");
        assert_eq!(row.fields[0].before.as_deref(), Some("Works at Acme"));
        assert_eq!(row.fields[0].after.as_deref(), Some("Works at Acme, Milan"));
        let on_item = history
            .iter()
            .find(|row| row.operation == "note" && row.about.is_some())
            .unwrap();
        assert_eq!(on_item.about.as_deref(), Some("Send the keys"));
        assert_eq!(on_item.subject, "Due after the audit");

        let removal = remove_note(&mut library, note).unwrap();
        assert_eq!(person_page(&library, giulia).unwrap().notes.len(), 1);
        assert_eq!(
            remove_note(&mut library, note),
            Err("note_not_found".to_owned())
        );
        crate::knowledge::undo(&mut library, parse_id(&removal).unwrap()).unwrap();
        assert_eq!(person_page(&library, giulia).unwrap().notes.len(), 2);
    }

    #[test]
    fn a_change_by_the_curator_cites_where_it_read_it() {
        let (_dir, mut library) = open();
        let source = library
            .create_note("Weekly", "Giulia sends the keys")
            .unwrap();
        let version = library.current_version(source.id).unwrap().unwrap();
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": "Send the keys",
                                  "project_id": atlas.to_string()})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Opened,
                    version_id: version.id,
                    segment_id: None,
                    recording_note_id: None,
                    char_start: Some(0),
                    char_end: Some(21),
                    quote: "Giulia sends the keys".into(),
                }]),
            )
            .unwrap();
        let history = project_history(&library, atlas).unwrap();
        let row = &history[0];
        assert_eq!(row.actor, "curator");
        let citation = row.citation.as_ref().unwrap();
        assert_eq!(citation.source_id, source.id.to_string());
        assert_eq!(citation.char_start, Some(0));
        assert_eq!(row.source.as_ref().unwrap().title, "Weekly");
        assert_eq!(row.reason, None);
        assert_eq!(row.reason_source, None);
    }

    #[test]
    fn the_trash_shows_in_the_history_with_its_reason() {
        let (_dir, mut library) = open();
        let source = library.create_note("", "Giulia sends the keys").unwrap();
        let version = library.current_version(source.id).unwrap().unwrap();
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": "Send the keys",
                                  "project_id": atlas.to_string()})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Opened,
                    version_id: version.id,
                    segment_id: None,
                    recording_note_id: None,
                    char_start: Some(0),
                    char_end: Some(21),
                    quote: "Giulia sends the keys".into(),
                }]),
            )
            .unwrap();

        crate::trash::move_to_trash(&mut library, source.id).unwrap();
        let history = project_history(&library, atlas).unwrap();
        let hidden = &history[0];
        assert_eq!(hidden.actor, "curator");
        assert_eq!(hidden.operation, "remove");
        assert_eq!(hidden.subject, "Send the keys");
        assert_eq!(hidden.reason, Some("sourceTrashed"));
        // Named while in the trash, by the start of its text since it has no title.
        assert_eq!(
            hidden.reason_source.as_deref(),
            Some("Giulia sends the keys")
        );
        // A source in the trash is not linked, nor its quote shown.
        assert!(hidden.source.is_none() && hidden.citation.is_none());
        let json = serde_json::to_value(hidden).unwrap();
        assert_eq!(json["reason"], "sourceTrashed");
        assert_eq!(json["reasonSource"], "Giulia sends the keys");

        // Restored: the curator undoes the hiding, and the row reads undone.
        library.restore(source.id).unwrap();
        let history = project_history(&library, atlas).unwrap();
        assert_eq!(history[0].id, hidden.id);
        assert_eq!(history[0].state, "undone");
        assert_eq!(history[0].reason, Some("sourceTrashed"));

        crate::trash::move_to_trash(&mut library, source.id).unwrap();
        crate::trash::delete_for_good(&mut library, source.id).unwrap();
        let history = project_history(&library, atlas).unwrap();
        let trashed = history
            .iter()
            .find(|row| row.reason == Some("sourceTrashed"))
            .unwrap();
        // Deleted for good: the reason stays, the name is gone.
        assert_eq!(trashed.reason_source, None);
    }

    #[test]
    fn renaming_shows_the_name_before_and_after() {
        let (_dir, mut library) = open();
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        crate::knowledge::update_project(&mut library, atlas, Some("Atlas SSO"), None, None)
            .unwrap();
        let history = project_history(&library, atlas).unwrap();
        assert_eq!(history[0].operation, "update");
        assert_eq!(history[0].subject, "Atlas SSO");
        assert_eq!(
            history[0].fields,
            vec![HistoryFieldPayload {
                key: "name",
                before: Some("Atlas".into()),
                after: Some("Atlas SSO".into()),
            }]
        );
    }
}
