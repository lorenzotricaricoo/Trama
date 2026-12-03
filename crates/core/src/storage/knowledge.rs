//! Phase 2 knowledge: projects, people, items and their evidence, the curator's runs,
//! doubts and notes. See `docs/architecture/data-model.md` (Phase 2: knowledge).
//!
//! Every write to a project, a person, an item, an assignment or a curator note goes
//! through a [`Change`] (see [`super::changes`]), so it can be undone. This module holds
//! the records and the reads; the curator itself (model calls) lives elsewhere.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::changes::{self, Fields};
use super::source_changes;
use super::{Id, Library, Result, StorageError, Timestamp, enum_column, id_column, new_id};

/// Implements serde for stored enums with their text form, for the JSON of doubts.
macro_rules! serde_text {
    ($($name:ident),+ $(,)?) => {$(
        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }
    )+};
}

text_enum! {
    /// One of the six project colours (`docs/design/tokens.css`).
    ProjectColor {
        Pc1 = "pc1",
        Pc2 = "pc2",
        Pc3 = "pc3",
        Pc4 = "pc4",
        Pc5 = "pc5",
        Pc6 = "pc6",
    }
}

text_enum! {
    /// What an item is.
    ItemKind {
        Decision = "decision",
        Action = "action",
        Requirement = "requirement",
        OpenQuestion = "open_question",
    }
}

text_enum! {
    /// Where an item is in its life. Which states apply depends on the kind: actions are
    /// `open`, `done` or `dropped`; decisions `active` or `replaced`; requirements `active`
    /// or `dropped`; open questions `open` or `answered`.
    ItemState {
        Open = "open",
        Done = "done",
        Dropped = "dropped",
        Active = "active",
        Replaced = "replaced",
        Answered = "answered",
    }
}

impl ItemKind {
    /// The state of a new item of this kind.
    pub const fn initial_state(self) -> ItemState {
        match self {
            Self::Action | Self::OpenQuestion => ItemState::Open,
            Self::Decision | Self::Requirement => ItemState::Active,
        }
    }
}

text_enum! {
    /// Who made a change, or closed an action.
    Actor {
        Curator = "curator",
        User = "user",
    }
}

text_enum! {
    /// What a change did.
    Operation {
        Create = "create",
        Update = "update",
        Remove = "remove",
        Merge = "merge",
        Assign = "assign",
        Unassign = "unassign",
        Close = "close",
        Note = "note",
    }
}

text_enum! {
    /// What a change, or a curator note, is about.
    TargetKind {
        Project = "project",
        Person = "person",
        Item = "item",
        Assignment = "assignment",
        CuratorNote = "curator_note",
    }
}

text_enum! {
    /// Why the curator made a change outside a run on the text of a source: the source
    /// changed state. The change records the source too ([`Change::source_id`]).
    ChangeReason {
        /// The source was moved to the trash: what only it backs is hidden.
        SourceTrashed = "source_trashed",
        /// The source was taken out of the trash: what hiding it took away comes back.
        SourceRestored = "source_restored",
        /// The source was purged: items left without evidence are removed.
        SourcePurged = "source_purged",
        /// A new version of the source no longer says what an earlier one said.
        SourceEdited = "source_edited",
    }
}

text_enum! {
    /// Whether the effect of a change is in place.
    ChangeState {
        Applied = "applied",
        Undone = "undone",
    }
}

text_enum! {
    /// What a quote says about its item.
    EvidenceRole {
        /// The item was first said here.
        Opened = "opened",
        Updated = "updated",
        /// An action done, a question answered, a decision replaced.
        Closed = "closed",
        Mentioned = "mentioned",
    }
}

text_enum! {
    /// One run of the curator.
    CurationState {
        Running = "running",
        Done = "done",
        Failed = "failed",
    }
}

text_enum! {
    /// What a doubt asks.
    DoubtKind {
        NewProject = "new_project",
        Assignment = "assignment",
        SamePerson = "same_person",
        Item = "item",
        CloseAction = "close_action",
        ReplaceDecision = "replace_decision",
        /// Two projects that may be the same project, from the maintenance pass.
        SameProject = "same_project",
    }
}

text_enum! {
    /// Where a doubt is.
    DoubtState {
        Open = "open",
        Answered = "answered",
        Skipped = "skipped",
        /// The question no longer applies.
        Obsolete = "obsolete",
    }
}

serde_text!(ProjectColor, Operation, TargetKind, EvidenceRole);

/// A project. It exists only once the user confirms it.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub id: Id,
    pub name: String,
    /// One line on what the project is about, sent to the model for the assignment.
    pub description: String,
    /// A Phosphor icon name.
    pub icon: Option<String>,
    pub color: Option<ProjectColor>,
    /// Other names of the project, sorted.
    pub aliases: Vec<String>,
    pub merged_into_id: Option<Id>,
    pub archived_at: Option<Timestamp>,
    pub removed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A person found in the sources, or the user.
#[derive(Debug, Clone, PartialEq)]
pub struct Person {
    pub id: Id,
    /// The fullest name known; empty only for the user until they give one.
    pub name: String,
    /// Role or company; empty when unknown.
    pub role: String,
    /// The user, whose voice is the microphone track. There is exactly one.
    pub is_me: bool,
    /// A first name, a nickname or another spelling, sorted.
    pub aliases: Vec<String>,
    pub merged_into_id: Option<Id>,
    pub removed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A source belonging to a project.
#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    pub id: Id,
    pub source_id: Id,
    pub project_id: Id,
    /// The curator's confidence; `None` when the user made the assignment.
    pub confidence: Option<f64>,
    pub removed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A decision, an action, a requirement or an open question.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: Id,
    pub kind: ItemKind,
    /// One sentence, in the language of the source.
    pub text: String,
    pub project_id: Option<Id>,
    pub state: ItemState,
    /// For actions: who committed to it.
    pub owner_id: Option<Id>,
    /// For actions: the date mentioned (`YYYY-MM-DD`).
    pub due_on: Option<String>,
    /// For decisions: when it was taken (`YYYY-MM-DD`).
    pub decided_on: Option<String>,
    /// For a replaced decision: the decision that replaces it.
    pub replaced_by_id: Option<Id>,
    /// For a closed action: closed by the curator (with evidence) or by the user.
    pub closed_by: Option<Actor>,
    pub merged_into_id: Option<Id>,
    pub removed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// What vouches for an item ([`Library::item_origin`]); the rule that reads it is
/// [`crate::curator::confidence`].
#[derive(Debug, Clone, PartialEq)]
pub struct ItemOrigin {
    /// The user wrote the item (also by answering a doubt) or changed one of its fields,
    /// and that change is in place: an undone edit no longer counts. Moving the item to a
    /// project, merging it and removing it are not edits of what it says.
    ///
    /// Narrower than `source_changes::user_owned_item`, the rule that keeps a source from
    /// taking an item away: there any act of the user counts (an undo, a note, even
    /// undone), since the item must be protected; here only what says the item is right.
    pub by_user: bool,
    /// The confidence the curator recorded the item with, and the model of that run as
    /// kept on the change (empty when it is not known); `None` when no confidence was
    /// recorded.
    pub curator: Option<(f64, String)>,
}

/// A quote from a source version backing an item or a person.
#[derive(Debug, Clone, PartialEq)]
pub struct Evidence {
    pub id: Id,
    pub item_id: Option<Id>,
    pub person_id: Option<Id>,
    /// The change that added it; the quote is shown while that change is applied.
    pub change_id: Option<Id>,
    pub role: EvidenceRole,
    pub version_id: Id,
    /// For a meeting: the transcript segment with the quote.
    pub segment_id: Option<i64>,
    /// Or the note taken while recording.
    pub recording_note_id: Option<Id>,
    /// For a note: the stretch of text, in characters of the version.
    pub char_start: Option<u32>,
    pub char_end: Option<u32>,
    pub quote: String,
    pub created_at: Timestamp,
}

/// A quote to store with a change, or to show on a doubt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewEvidence {
    pub role: EvidenceRole,
    pub version_id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_note_id: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char_start: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char_end: Option<u32>,
    pub quote: String,
}

/// An item with the quotes that back it, oldest first.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemWithEvidence {
    pub item: Item,
    pub evidence: Vec<Evidence>,
}

/// Which items [`Library::items`] returns. Removed and merged items are never returned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemFilter {
    /// Items of this project, or of a project merged into it.
    pub project_id: Option<Id>,
    /// Actions owned by this person, or by a person merged into them.
    pub owner_id: Option<Id>,
    pub kind: Option<ItemKind>,
    /// Only items in this state.
    pub state: Option<ItemState>,
}

/// One run of the curator on a source version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Curation {
    pub id: Id,
    pub version_id: Id,
    /// The `curate` job that ran it.
    pub job_id: Option<Id>,
    pub model: String,
    pub prompt_version: String,
    pub state: CurationState,
    pub started_at: Timestamp,
    pub finished_at: Option<Timestamp>,
}

/// One entry in the history.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: Id,
    pub at: Timestamp,
    pub actor: Actor,
    pub operation: Operation,
    pub target_kind: TargetKind,
    pub target_id: Id,
    /// The values of the changed fields before; `None` for a creation.
    pub before: Option<Fields>,
    /// The values of the changed fields after (for a creation, every field given).
    pub after: Fields,
    /// The run that proposed it; `None` for a change by the user.
    pub curation_id: Option<Id>,
    pub confidence: Option<f64>,
    /// The doubt whose answer applied it.
    pub doubt_id: Option<Id>,
    /// Undoing that change also undoes this one.
    pub depends_on_id: Option<Id>,
    /// For an undo (or a redo, the undo of an undo): the change it reverts.
    pub undoes_id: Option<Id>,
    /// Whether the change's effect is in place.
    pub state: ChangeState,
    /// See [`Library::apply_change`]; `None` for undos and redos.
    pub fingerprint: Option<String>,
    /// The source that caused the change: the one its run (or the doubt it answers) read,
    /// or the one that changed state. It is kept when the source is purged. `None` for a
    /// change by the user that is not an answer.
    pub source_id: Option<Id>,
    /// Why the curator made it, when it is not a run on the text of the source.
    pub reason: Option<ChangeReason>,
}

/// A change to apply with [`Library::apply_change`].
///
/// `after` holds field values by column name. Projects and people also take `aliases`,
/// a list of names. Timestamps (`removed_at`) and `closed_by` are filled in by the core.
#[derive(Debug, Clone, PartialEq)]
pub struct NewChange {
    pub actor: Actor,
    pub operation: Operation,
    pub target_kind: TargetKind,
    /// The record to change; for a creation, the id to give it (a new one when `None`).
    pub target_id: Option<Id>,
    pub after: Fields,
    /// Quotes to store with the change, for an item or a person.
    pub evidence: Vec<NewEvidence>,
    pub curation_id: Option<Id>,
    pub confidence: Option<f64>,
    pub depends_on_id: Option<Id>,
    /// The source that caused it; filled in from the run when `curation_id` is given.
    pub source_id: Option<Id>,
    pub reason: Option<ChangeReason>,
}

impl NewChange {
    fn new(
        actor: Actor,
        operation: Operation,
        target_kind: TargetKind,
        target_id: Option<Id>,
        after: Fields,
    ) -> Self {
        Self {
            actor,
            operation,
            target_kind,
            target_id,
            after,
            evidence: Vec::new(),
            curation_id: None,
            confidence: None,
            depends_on_id: None,
            source_id: None,
            reason: None,
        }
    }

    /// Creates a project, a person or an item with the given fields.
    pub fn create(actor: Actor, target_kind: TargetKind, fields: Fields) -> Self {
        Self::new(actor, Operation::Create, target_kind, None, fields)
    }

    /// Changes some fields of a record.
    pub fn update(actor: Actor, target_kind: TargetKind, id: Id, fields: Fields) -> Self {
        Self::new(actor, Operation::Update, target_kind, Some(id), fields)
    }

    /// Removes a project, a person, an item or a curator note (it can be undone).
    pub fn remove(actor: Actor, target_kind: TargetKind, id: Id) -> Self {
        Self::new(
            actor,
            Operation::Remove,
            target_kind,
            Some(id),
            Fields::new(),
        )
    }

    /// Merges a project, a person or an item into another one of the same kind.
    pub fn merge(actor: Actor, target_kind: TargetKind, id: Id, into: Id) -> Self {
        let mut fields = Fields::new();
        fields.insert("merged_into_id".into(), into.to_string().into());
        Self::new(actor, Operation::Merge, target_kind, Some(id), fields)
    }

    /// Closes an action as `done` or `dropped`, recording who closed it.
    pub fn close(actor: Actor, action_id: Id, state: ItemState) -> Self {
        let mut fields = Fields::new();
        fields.insert("state".into(), state.as_str().into());
        Self::new(
            actor,
            Operation::Close,
            TargetKind::Item,
            Some(action_id),
            fields,
        )
    }

    /// Assigns a source to a project. The curator gives its confidence.
    pub fn assign(actor: Actor, source_id: Id, project_id: Id, confidence: Option<f64>) -> Self {
        let mut fields = Fields::new();
        fields.insert("source_id".into(), source_id.to_string().into());
        fields.insert("project_id".into(), project_id.to_string().into());
        let mut change = Self::new(
            actor,
            Operation::Assign,
            TargetKind::Assignment,
            None,
            fields,
        );
        change.confidence = confidence;
        change
    }

    /// Removes an assignment.
    pub fn unassign(actor: Actor, assignment_id: Id) -> Self {
        Self::new(
            actor,
            Operation::Unassign,
            TargetKind::Assignment,
            Some(assignment_id),
            Fields::new(),
        )
    }

    /// Writes a note to the curator about a project, a person or an item.
    pub fn note(target_kind: TargetKind, target_id: Id, text: &str) -> Self {
        let mut fields = Fields::new();
        fields.insert("target_kind".into(), target_kind.as_str().into());
        fields.insert("target_id".into(), target_id.to_string().into());
        fields.insert("text".into(), text.into());
        Self::new(
            Actor::User,
            Operation::Note,
            TargetKind::CuratorNote,
            None,
            fields,
        )
    }

    /// Gives the id of the record to create.
    pub fn with_id(mut self, id: Id) -> Self {
        self.target_id = Some(id);
        self
    }

    /// Adds quotes backing the change.
    pub fn with_evidence(mut self, evidence: Vec<NewEvidence>) -> Self {
        self.evidence = evidence;
        self
    }

    /// Records the curator's run and confidence.
    pub fn from_curation(mut self, curation_id: Id, confidence: f64) -> Self {
        self.curation_id = Some(curation_id);
        self.confidence = Some(confidence);
        self
    }

    /// Records the source that caused the change and why.
    pub fn because(mut self, source_id: Id, reason: ChangeReason) -> Self {
        self.source_id = Some(source_id);
        self.reason = Some(reason);
        self
    }

    /// Makes the change depend on another: undoing that one also undoes this one.
    pub fn depending_on(mut self, change_id: Id) -> Self {
        self.depends_on_id = Some(change_id);
        self
    }
}

/// What [`Library::apply_change`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum ChangeOutcome {
    Applied(Box<Change>),
    Skipped(SkipReason),
}

impl ChangeOutcome {
    /// The change, if it was applied.
    pub fn applied(self) -> Option<Change> {
        match self {
            Self::Applied(change) => Some(*change),
            Self::Skipped(_) => None,
        }
    }
}

/// Why a change was not applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The values are already in place.
    NoChange,
    /// The user undid or removed the same change: the curator does not apply it again.
    RefusedByUser,
    /// The user changed every field last: the curator leaves them alone.
    ChangedByUser,
}

/// A correction or some context the user writes for the curator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuratorNote {
    pub id: Id,
    /// `project`, `person` or `item`.
    pub target_kind: TargetKind,
    pub target_id: Id,
    pub text: String,
    pub removed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A question the curator asks instead of applying changes it is not sure of.
#[derive(Debug, Clone, PartialEq)]
pub struct Doubt {
    pub id: Id,
    pub kind: DoubtKind,
    pub curation_id: Option<Id>,
    pub question: DoubtQuestion,
    /// The quotes to show on the card.
    pub evidence: Vec<NewEvidence>,
    pub state: DoubtState,
    pub answer: Option<DoubtAnswer>,
    pub created_at: Timestamp,
    pub answered_at: Option<Timestamp>,
}

/// The options of a doubt, with the curator's proposal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoubtQuestion {
    /// The key of the option the curator proposes.
    pub proposal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    pub options: Vec<DoubtOption>,
}

/// One answer to a doubt and the changes it applies (none for "no").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoubtOption {
    /// For example `yes` or `no`.
    pub key: String,
    #[serde(default)]
    pub changes: Vec<ProposedChange>,
}

/// A change proposed in a doubt, applied as a change by the user when chosen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposedChange {
    pub operation: Operation,
    pub target_kind: TargetKind,
    /// The record to change, or the id to give a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_id: Option<Id>,
    #[serde(default)]
    pub after: Fields,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<NewEvidence>,
    /// Index of an earlier change of the same option this one depends on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<usize>,
    /// Or a change made before the doubt, for example the assignment that brought the
    /// item; used when `depends_on` is not given and that change is still applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on_id: Option<Id>,
}

/// The key of the answer "another person" or "another project" (#148): not one of a
/// doubt's options, it carries the records the user chose ([`DoubtAnswer::other`]).
pub const OTHER_OPTION: &str = "other";

/// Why an answer is refused because the library changed since the card was read: the
/// card is out of date, not the answer wrong.
pub const DOUBT_ALREADY_ANSWERED: &str = "this doubt was already answered";
pub const DOUBT_NO_LONGER_APPLIES: &str = "this doubt no longer applies";
pub const CHOSEN_RECORD_REMOVED: &str = "the chosen person or project was removed";
/// Why a new person or project of an answer is refused (#148): the name is someone's.
pub const NAME_TAKEN: &str = "a person or project already goes by this name";

/// The user's answer to a doubt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DoubtAnswer {
    /// The key of the chosen option, or [`OTHER_OPTION`].
    pub option: String,
    /// For a new project: another name, icon or colour ("yes, but").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectOverrides>,
    /// For [`OTHER_OPTION`]: the people or projects the user chose instead of the ones
    /// the curator proposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<OtherAnswer>,
}

impl DoubtAnswer {
    /// The option with this key, as proposed.
    pub fn choose(option: impl Into<String>) -> Self {
        Self {
            option: option.into(),
            project: None,
            other: None,
        }
    }

    /// Another person or project than those proposed: existing ones (`ids`) and a new
    /// one to create (`new_name`). A `same_person` or `same_project` doubt takes one
    /// record; an `assignment` or `new_project` doubt one or more projects.
    pub fn other(ids: Vec<Id>, new_name: Option<String>) -> Self {
        Self {
            option: OTHER_OPTION.to_owned(),
            project: None,
            other: Some(OtherAnswer {
                ids,
                new_name,
                created_id: None,
            }),
        }
    }
}

/// The records of an answer "another person" or "another project".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherAnswer {
    /// Existing people or projects. Once answered, each is the record it had been merged
    /// into at that moment, if it had been merged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<Id>,
    /// The name of a person or a project to create.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// Set by the core: the record it created for `new_name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_id: Option<Id>,
}

/// What the user changes of a proposed project when accepting it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ProjectColor>,
}

/// A doubt to store.
#[derive(Debug, Clone, PartialEq)]
pub struct NewDoubt {
    pub kind: DoubtKind,
    pub curation_id: Option<Id>,
    pub question: DoubtQuestion,
    pub evidence: Vec<NewEvidence>,
}

fn opt_id(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<Id>> {
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        Id::parse_str(&text).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                err.into(),
            )
        })
    })
    .transpose()
}

fn opt_enum<T>(row: &Row<'_>, index: usize) -> rusqlite::Result<Option<T>>
where
    T: std::str::FromStr<Err = StorageError>,
{
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        text.parse().map_err(|err: StorageError| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                err.into(),
            )
        })
    })
    .transpose()
}

fn json_column<T: serde::de::DeserializeOwned>(row: &Row<'_>, index: usize) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    serde_json::from_str(&text).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(index, rusqlite::types::Type::Text, err.into())
    })
}

fn opt_json_column<T: serde::de::DeserializeOwned>(
    row: &Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<T>> {
    let text: Option<String> = row.get(index)?;
    text.map(|text| {
        serde_json::from_str(&text).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                err.into(),
            )
        })
    })
    .transpose()
}

pub(super) fn to_json<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|err| StorageError::Corrupt(err.to_string()))
}

const PROJECT_COLUMNS: &str = "id, name, description, icon, color, merged_into_id, archived_at, \
     removed_at, created_at, updated_at";

fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    Ok(Project {
        id: id_column(row, 0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        icon: row.get(3)?,
        color: opt_enum(row, 4)?,
        aliases: Vec::new(),
        merged_into_id: opt_id(row, 5)?,
        archived_at: row.get(6)?,
        removed_at: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

const PERSON_COLUMNS: &str =
    "id, name, role, is_me, merged_into_id, removed_at, created_at, updated_at";

fn person_row(row: &Row<'_>) -> rusqlite::Result<Person> {
    Ok(Person {
        id: id_column(row, 0)?,
        name: row.get(1)?,
        role: row.get(2)?,
        is_me: row.get(3)?,
        aliases: Vec::new(),
        merged_into_id: opt_id(row, 4)?,
        removed_at: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

const ASSIGNMENT_COLUMNS: &str =
    "id, source_id, project_id, confidence, removed_at, created_at, updated_at";

fn assignment_row(row: &Row<'_>) -> rusqlite::Result<Assignment> {
    Ok(Assignment {
        id: id_column(row, 0)?,
        source_id: id_column(row, 1)?,
        project_id: id_column(row, 2)?,
        confidence: row.get(3)?,
        removed_at: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

const ITEM_COLUMNS: &str = "id, kind, text, project_id, state, owner_id, due_on, decided_on, \
     replaced_by_id, closed_by, merged_into_id, removed_at, created_at, updated_at";

fn item_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    Ok(Item {
        id: id_column(row, 0)?,
        kind: enum_column(row, 1)?,
        text: row.get(2)?,
        project_id: opt_id(row, 3)?,
        state: enum_column(row, 4)?,
        owner_id: opt_id(row, 5)?,
        due_on: row.get(6)?,
        decided_on: row.get(7)?,
        replaced_by_id: opt_id(row, 8)?,
        closed_by: opt_enum(row, 9)?,
        merged_into_id: opt_id(row, 10)?,
        removed_at: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

pub(super) const EVIDENCE_COLUMNS: &str = "e.id, e.item_id, e.person_id, e.change_id, e.role, e.version_id, \
     e.segment_id, e.recording_note_id, e.char_start, e.char_end, e.quote, e.created_at";

pub(super) fn evidence_row(row: &Row<'_>) -> rusqlite::Result<Evidence> {
    Ok(Evidence {
        id: id_column(row, 0)?,
        item_id: opt_id(row, 1)?,
        person_id: opt_id(row, 2)?,
        change_id: opt_id(row, 3)?,
        role: enum_column(row, 4)?,
        version_id: id_column(row, 5)?,
        segment_id: row.get(6)?,
        recording_note_id: opt_id(row, 7)?,
        char_start: row.get(8)?,
        char_end: row.get(9)?,
        quote: row.get(10)?,
        created_at: row.get(11)?,
    })
}

const CURATION_COLUMNS: &str =
    "id, version_id, job_id, model, prompt_version, state, started_at, finished_at";

fn curation_row(row: &Row<'_>) -> rusqlite::Result<Curation> {
    Ok(Curation {
        id: id_column(row, 0)?,
        version_id: id_column(row, 1)?,
        job_id: opt_id(row, 2)?,
        model: row.get(3)?,
        prompt_version: row.get(4)?,
        state: enum_column(row, 5)?,
        started_at: row.get(6)?,
        finished_at: row.get(7)?,
    })
}

pub(super) const CHANGE_COLUMNS: &str = "id, at, actor, operation, target_kind, target_id, before, \
     after, curation_id, confidence, doubt_id, depends_on_id, undoes_id, state, fingerprint, \
     source_id, reason";

pub(super) fn change_row(row: &Row<'_>) -> rusqlite::Result<Change> {
    Ok(Change {
        id: id_column(row, 0)?,
        at: row.get(1)?,
        actor: enum_column(row, 2)?,
        operation: enum_column(row, 3)?,
        target_kind: enum_column(row, 4)?,
        target_id: id_column(row, 5)?,
        before: opt_json_column(row, 6)?,
        after: json_column(row, 7)?,
        curation_id: opt_id(row, 8)?,
        confidence: row.get(9)?,
        doubt_id: opt_id(row, 10)?,
        depends_on_id: opt_id(row, 11)?,
        undoes_id: opt_id(row, 12)?,
        state: enum_column(row, 13)?,
        fingerprint: row.get(14)?,
        source_id: opt_id(row, 15)?,
        reason: opt_enum(row, 16)?,
    })
}

const NOTE_COLUMNS: &str = "id, target_kind, target_id, text, removed_at, created_at, updated_at";

fn note_row(row: &Row<'_>) -> rusqlite::Result<CuratorNote> {
    Ok(CuratorNote {
        id: id_column(row, 0)?,
        target_kind: enum_column(row, 1)?,
        target_id: id_column(row, 2)?,
        text: row.get(3)?,
        removed_at: row.get(4)?,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

pub(super) const DOUBT_COLUMNS: &str =
    "id, kind, curation_id, question, evidence, state, answer, created_at, answered_at";

pub(super) fn doubt_row(row: &Row<'_>) -> rusqlite::Result<Doubt> {
    Ok(Doubt {
        id: id_column(row, 0)?,
        kind: enum_column(row, 1)?,
        curation_id: opt_id(row, 2)?,
        question: json_column(row, 3)?,
        evidence: json_column(row, 4)?,
        state: enum_column(row, 5)?,
        answer: opt_json_column(row, 6)?,
        created_at: row.get(7)?,
        answered_at: row.get(8)?,
    })
}

fn aliases(conn: &Connection, table: &str, column: &str, id: Id) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT alias FROM {table} WHERE {column} = ?1 ORDER BY alias COLLATE NOCASE"
    ))?;
    let rows = stmt.query_map([id.to_string()], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn with_project_aliases(conn: &Connection, mut project: Project) -> Result<Project> {
    project.aliases = aliases(conn, "project_alias", "project_id", project.id)?;
    Ok(project)
}

fn with_person_aliases(conn: &Connection, mut person: Person) -> Result<Person> {
    person.aliases = aliases(conn, "person_alias", "person_id", person.id)?;
    Ok(person)
}

pub(super) fn load_project(conn: &Connection, id: Id) -> Result<Project> {
    let project = conn
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM project WHERE id = ?1"),
            [id.to_string()],
            project_row,
        )
        .optional()?
        .ok_or_else(|| StorageError::not_found("project", id))?;
    with_project_aliases(conn, project)
}

pub(super) fn load_person(conn: &Connection, id: Id) -> Result<Person> {
    let person = conn
        .query_row(
            &format!("SELECT {PERSON_COLUMNS} FROM person WHERE id = ?1"),
            [id.to_string()],
            person_row,
        )
        .optional()?
        .ok_or_else(|| StorageError::not_found("person", id))?;
    with_person_aliases(conn, person)
}

fn load_item(conn: &Connection, id: Id) -> Result<Item> {
    conn.query_row(
        &format!("SELECT {ITEM_COLUMNS} FROM item WHERE id = ?1"),
        [id.to_string()],
        item_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("item", id))
}

/// Quotes shown for an item or a person: those added by a change that is applied, or
/// by no change, from sources that are not in the trash.
fn visible_evidence(conn: &Connection, column: &str, id: Id) -> Result<Vec<Evidence>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {EVIDENCE_COLUMNS} FROM evidence e LEFT JOIN change c ON c.id = e.change_id
         JOIN source_version v ON v.id = e.version_id
         JOIN source s ON s.id = v.source_id
         WHERE e.{column} = ?1 AND (e.change_id IS NULL OR c.state = 'applied')
           AND s.deleted_at IS NULL
         ORDER BY e.created_at, e.rowid"
    ))?;
    let rows = stmt.query_map([id.to_string()], evidence_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn load_doubt(conn: &Connection, id: Id) -> Result<Doubt> {
    conn.query_row(
        &format!("SELECT {DOUBT_COLUMNS} FROM doubt WHERE id = ?1"),
        [id.to_string()],
        doubt_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("doubt", id))
}

pub(super) fn load_note(conn: &Connection, id: Id) -> Result<CuratorNote> {
    conn.query_row(
        &format!("SELECT {NOTE_COLUMNS} FROM curator_note WHERE id = ?1"),
        [id.to_string()],
        note_row,
    )
    .optional()?
    .ok_or_else(|| StorageError::not_found("curator note", id))
}

/// Creates the user's person if the library has none yet (a new library, or one from
/// phase 1). Their name stays empty until they give one.
pub(super) fn ensure_me(conn: &Connection, now: Timestamp) -> Result<()> {
    conn.execute(
        "INSERT INTO person (id, name, is_me, created_at, updated_at)
         SELECT ?1, '', 1, ?2, ?2 WHERE NOT EXISTS (SELECT 1 FROM person WHERE is_me = 1)",
        params![new_id().to_string(), now],
    )?;
    Ok(())
}

/// The columns of a list, each with a table alias.
fn prefixed(columns: &str, alias: &str) -> String {
    columns
        .split(", ")
        .map(|c| format!("{alias}.{c}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A name as compared across sources: its words, in lower case.
pub(super) fn folded(name: &str) -> String {
    name.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name of the project a `new_project` doubt proposes, folded.
pub(super) fn proposed_project_name(question: &DoubtQuestion) -> Option<String> {
    question
        .options
        .iter()
        .flat_map(|option| &option.changes)
        .find(|c| c.operation == Operation::Create && c.target_kind == TargetKind::Project)
        .and_then(|c| c.after.get("name"))
        .and_then(serde_json::Value::as_str)
        .map(folded)
        .filter(|name| !name.is_empty())
}

/// Answers the other open or skipped `new_project` doubts proposing the same project as
/// `doubt` (other sources whose run proposed it) like `doubt` was answered. When it was
/// accepted (`created` is the proposed project id and the change that created it), each
/// of their sources is assigned to the new project at the confidence of its run, with
/// the items that go with it: changes by the curator, recorded with that run and
/// depending on the creation of the project.
fn answer_siblings(
    conn: &Connection,
    now: Timestamp,
    doubt: &Doubt,
    answer: &DoubtAnswer,
    created: Option<(Id, Id)>,
) -> Result<Vec<Change>> {
    let Some(name) = proposed_project_name(&doubt.question) else {
        return Ok(Vec::new());
    };
    let siblings: Vec<Doubt> = {
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {DOUBT_COLUMNS} FROM doubt
             WHERE kind = 'new_project' AND state IN ('open', 'skipped') AND id <> ?1
             ORDER BY created_at, id"
        ))?;
        stmt.query_map([doubt.id.to_string()], doubt_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut out = Vec::new();
    for sibling in siblings {
        if proposed_project_name(&sibling.question).as_deref() != Some(name.as_str()) {
            continue;
        }
        let option = sibling
            .question
            .options
            .iter()
            .find(|option| option.key == answer.option);
        if let (Some(option), Some((project, created_change))) = (option, created) {
            let proposed_project = option
                .changes
                .iter()
                .find(|c| c.operation == Operation::Create && c.target_kind == TargetKind::Project)
                .and_then(|c| c.target_id);
            if let Some(proposed_project) = proposed_project {
                let swap = |value: &serde_json::Value| match value.as_str() {
                    Some(text) if text == proposed_project.to_string() => {
                        serde_json::Value::from(project.to_string())
                    }
                    _ => value.clone(),
                };
                let mut applied: Vec<Option<Id>> = Vec::with_capacity(option.changes.len());
                for proposed in &option.changes {
                    if proposed.operation == Operation::Create
                        && proposed.target_kind == TargetKind::Project
                    {
                        applied.push(Some(created_change));
                        continue;
                    }
                    let depends_on_id = match proposed.depends_on {
                        Some(index) => applied.get(index).copied().flatten(),
                        None => proposed.depends_on_id,
                    };
                    let confidence = sibling.question.confidence.map(|c| c.clamp(0.0, 1.0));
                    let change = NewChange {
                        actor: Actor::Curator,
                        operation: proposed.operation,
                        target_kind: proposed.target_kind,
                        target_id: proposed
                            .target_id
                            .map(|id| if id == proposed_project { project } else { id }),
                        after: proposed
                            .after
                            .iter()
                            .map(|(key, value)| (key.clone(), swap(value)))
                            .collect(),
                        evidence: proposed.evidence.clone(),
                        curation_id: sibling.curation_id,
                        confidence,
                        depends_on_id,
                        source_id: None,
                        reason: None,
                    };
                    match changes::apply(conn, now, change, Some(sibling.id))? {
                        ChangeOutcome::Applied(change) => {
                            applied.push(Some(change.id));
                            out.push(*change);
                        }
                        ChangeOutcome::Skipped(_) => applied.push(None),
                    }
                }
            }
        }
        conn.execute(
            "UPDATE doubt SET state = 'answered', answer = ?2, answered_at = ?3 WHERE id = ?1",
            params![
                sibling.id.to_string(),
                to_json(&DoubtAnswer::choose(answer.option.clone()))?,
                now
            ],
        )?;
    }
    Ok(out)
}

/// A record and every record merged into it, directly or through others.
pub(super) fn merged_family(table: &str) -> String {
    format!(
        "WITH RECURSIVE family (id) AS (
             SELECT ?1
             UNION SELECT t.id FROM {table} t JOIN family f ON t.merged_into_id = f.id
         )"
    )
}

impl Library {
    /// Projects that are neither removed nor merged, archived ones included, by name.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {PROJECT_COLUMNS} FROM project
             WHERE removed_at IS NULL AND merged_into_id IS NULL
             ORDER BY name COLLATE NOCASE, id"
        ))?;
        let projects = stmt
            .query_map([], project_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        projects
            .into_iter()
            .map(|project| with_project_aliases(&self.conn, project))
            .collect()
    }

    /// A project by id, whatever its state.
    pub fn project(&self, id: Id) -> Result<Project> {
        load_project(&self.conn, id)
    }

    /// People who are neither removed nor merged, the user first, then by name.
    pub fn people(&self) -> Result<Vec<Person>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {PERSON_COLUMNS} FROM person
             WHERE removed_at IS NULL AND merged_into_id IS NULL
             ORDER BY is_me DESC, name COLLATE NOCASE, id"
        ))?;
        let people = stmt
            .query_map([], person_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        people
            .into_iter()
            .map(|person| with_person_aliases(&self.conn, person))
            .collect()
    }

    /// A person by id, whatever their state.
    pub fn person(&self, id: Id) -> Result<Person> {
        load_person(&self.conn, id)
    }

    /// The user.
    pub fn me(&self) -> Result<Person> {
        let id: String = self
            .conn
            .query_row("SELECT id FROM person WHERE is_me = 1", [], |row| {
                row.get(0)
            })
            .optional()?
            .ok_or_else(|| StorageError::Corrupt("the library has no user".into()))?;
        load_person(&self.conn, super::parse_id(&id)?)
    }

    /// Quotes that mention a person (or the people merged into them), oldest first. Quotes
    /// from sources in the trash are not shown.
    pub fn person_evidence(&self, id: Id) -> Result<Vec<Evidence>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{} SELECT {EVIDENCE_COLUMNS} FROM evidence e LEFT JOIN change c ON c.id = e.change_id
             JOIN source_version v ON v.id = e.version_id
             JOIN source s ON s.id = v.source_id
             WHERE e.person_id IN (SELECT id FROM family)
               AND (e.change_id IS NULL OR c.state = 'applied')
               AND s.deleted_at IS NULL
             ORDER BY e.created_at, e.rowid",
            merged_family("person")
        ))?;
        let rows = stmt.query_map([id.to_string()], evidence_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A quote by id, unless its change was undone or its source is in the trash: what a
    /// page cites.
    pub fn visible_quote(&self, id: Id) -> Result<Option<Evidence>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {EVIDENCE_COLUMNS} FROM evidence e LEFT JOIN change c ON c.id = e.change_id
                     JOIN source_version v ON v.id = e.version_id
                     JOIN source s ON s.id = v.source_id
                     WHERE e.id = ?1 AND (e.change_id IS NULL OR c.state = 'applied')
                       AND s.deleted_at IS NULL"
                ),
                [id.to_string()],
                evidence_row,
            )
            .optional()?)
    }

    /// Items matching `filter` with their evidence, oldest first.
    pub fn items(&self, filter: &ItemFilter) -> Result<Vec<ItemWithEvidence>> {
        let mut sql = format!(
            "SELECT {ITEM_COLUMNS} FROM item
             WHERE removed_at IS NULL AND merged_into_id IS NULL"
        );
        let mut args: Vec<String> = Vec::new();
        let family = |table: &str, column: &str, id: Id, args: &mut Vec<String>| {
            args.push(id.to_string());
            let n = args.len();
            format!(
                " AND {column} IN (WITH RECURSIVE family (id) AS (
                     SELECT ?{n}
                     UNION SELECT t.id FROM {table} t JOIN family f ON t.merged_into_id = f.id
                 ) SELECT id FROM family)"
            )
        };
        if let Some(project) = filter.project_id {
            sql += &family("project", "project_id", project, &mut args);
        }
        if let Some(owner) = filter.owner_id {
            sql += &family("person", "owner_id", owner, &mut args);
        }
        if let Some(kind) = filter.kind {
            args.push(kind.as_str().to_owned());
            sql += &format!(" AND kind = ?{}", args.len());
        }
        if let Some(state) = filter.state {
            args.push(state.as_str().to_owned());
            sql += &format!(" AND state = ?{}", args.len());
        }
        sql += " ORDER BY created_at, id";
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let items = stmt
            .query_map(rusqlite::params_from_iter(args), item_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        items
            .into_iter()
            .map(|item| {
                let evidence = visible_evidence(&self.conn, "item_id", item.id)?;
                Ok(ItemWithEvidence { item, evidence })
            })
            .collect()
    }

    /// An item by id, whatever its state, with its evidence.
    pub fn item(&self, id: Id) -> Result<ItemWithEvidence> {
        let item = load_item(&self.conn, id)?;
        let evidence = visible_evidence(&self.conn, "item_id", id)?;
        Ok(ItemWithEvidence { item, evidence })
    }

    /// The projects a source belongs to, as assignments that are not removed.
    pub fn assignments(&self, source_id: Id) -> Result<Vec<Assignment>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {ASSIGNMENT_COLUMNS} FROM assignment
             WHERE source_id = ?1 AND removed_at IS NULL ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map([source_id.to_string()], assignment_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// An assignment by id, whatever its state.
    pub fn assignment(&self, id: Id) -> Result<Assignment> {
        self.conn
            .query_row(
                &format!("SELECT {ASSIGNMENT_COLUMNS} FROM assignment WHERE id = ?1"),
                [id.to_string()],
                assignment_row,
            )
            .optional()?
            .ok_or_else(|| StorageError::not_found("assignment", id))
    }

    /// The sources of a project (and of the projects merged into it) that are not in the
    /// trash, newest first.
    pub fn project_sources(&self, project_id: Id) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "{} SELECT DISTINCT s.id, s.occurred_at FROM assignment a
             JOIN source s ON s.id = a.source_id
             WHERE a.project_id IN (SELECT id FROM family) AND a.removed_at IS NULL
               AND s.deleted_at IS NULL
             ORDER BY s.occurred_at DESC, s.id DESC",
            merged_family("project")
        ))?;
        let rows = stmt.query_map([project_id.to_string()], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Starts a run of the curator on a source version.
    pub fn start_curation(
        &mut self,
        version_id: Id,
        job_id: Option<Id>,
        model: &str,
        prompt_version: &str,
    ) -> Result<Curation> {
        let id = new_id();
        let now = self.now();
        self.conn.execute(
            "INSERT INTO curation (id, version_id, job_id, model, prompt_version, state, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6)",
            params![
                id.to_string(),
                version_id.to_string(),
                job_id.map(|id| id.to_string()),
                model,
                prompt_version,
                now
            ],
        )?;
        self.curation(id)
    }

    /// Marks a run of the curator as `done` or `failed`. A run that ends done forgets the
    /// replies kept for a retry by the runs of every version of its source (#174).
    pub fn finish_curation(&mut self, id: Id, state: CurationState) -> Result<Curation> {
        if state == CurationState::Running {
            return Err(StorageError::Invalid("a curation finishes done or failed"));
        }
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let finished = tx.execute(
            "UPDATE curation SET state = ?2, finished_at = ?3 WHERE id = ?1 AND state = 'running'",
            params![id.to_string(), state.as_str(), now],
        )?;
        if finished > 0 && state == CurationState::Done {
            super::replies::forget_for_source_of(&tx, id)?;
        }
        tx.commit()?;
        self.curation(id)
    }

    /// A run of the curator by id.
    pub fn curation(&self, id: Id) -> Result<Curation> {
        self.conn
            .query_row(
                &format!("SELECT {CURATION_COLUMNS} FROM curation WHERE id = ?1"),
                [id.to_string()],
                curation_row,
            )
            .optional()?
            .ok_or_else(|| StorageError::not_found("curation", id))
    }

    /// Writes a note to the curator about a project, a person or an item.
    pub fn add_curator_note(
        &mut self,
        target_kind: TargetKind,
        target_id: Id,
        text: &str,
    ) -> Result<CuratorNote> {
        let change = self.apply_user_change(NewChange::note(target_kind, target_id, text))?;
        load_note(&self.conn, change.target_id)
    }

    /// Changes the text of a curator note.
    pub fn edit_curator_note(&mut self, id: Id, text: &str) -> Result<CuratorNote> {
        let mut fields = Fields::new();
        fields.insert("text".into(), text.into());
        self.apply_user_change(NewChange::update(
            Actor::User,
            TargetKind::CuratorNote,
            id,
            fields,
        ))?;
        load_note(&self.conn, id)
    }

    /// Removes a curator note (it can be undone).
    pub fn remove_curator_note(&mut self, id: Id) -> Result<CuratorNote> {
        self.apply_user_change(NewChange::remove(Actor::User, TargetKind::CuratorNote, id))?;
        load_note(&self.conn, id)
    }

    /// The notes about a project, a person or an item that are not removed, oldest first.
    /// A project or a person also has the notes about those merged into it, as its page
    /// history does ([`Library::project_history`]): a merge only sets `merged_into_id`.
    pub fn curator_notes(
        &self,
        target_kind: TargetKind,
        target_id: Id,
    ) -> Result<Vec<CuratorNote>> {
        let family = match target_kind {
            TargetKind::Project => {
                "SELECT ?2 UNION SELECT t.id FROM project t
                                    JOIN family f ON t.merged_into_id = f.id"
            }
            TargetKind::Person => {
                "SELECT ?2 UNION SELECT t.id FROM person t
                                   JOIN family f ON t.merged_into_id = f.id"
            }
            _ => "SELECT ?2",
        };
        let mut stmt = self.conn.prepare_cached(&format!(
            "WITH RECURSIVE family (id) AS ({family})
             SELECT {NOTE_COLUMNS} FROM curator_note
             WHERE target_kind = ?1 AND target_id IN family AND removed_at IS NULL
             ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map(
            params![target_kind.as_str(), target_id.to_string()],
            note_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A curator note by id, whatever its state.
    pub fn curator_note(&self, id: Id) -> Result<CuratorNote> {
        load_note(&self.conn, id)
    }

    /// Applies a change by the user, which is never skipped except when nothing changes.
    fn apply_user_change(&mut self, change: NewChange) -> Result<Change> {
        match self.apply_change(change)? {
            ChangeOutcome::Applied(change) => Ok(*change),
            ChangeOutcome::Skipped(_) => Err(StorageError::Invalid("nothing to change")),
        }
    }

    /// Stores a doubt for the review queue.
    pub fn add_doubt(&mut self, doubt: NewDoubt) -> Result<Doubt> {
        if !doubt
            .question
            .options
            .iter()
            .any(|option| option.key == doubt.question.proposal)
        {
            return Err(StorageError::Invalid(
                "the proposal must be one of the options",
            ));
        }
        let id = new_id();
        let now = self.now();
        self.conn.execute(
            "INSERT INTO doubt (id, kind, curation_id, question, evidence, state, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6)",
            params![
                id.to_string(),
                doubt.kind.as_str(),
                doubt.curation_id.map(|id| id.to_string()),
                to_json(&doubt.question)?,
                to_json(&doubt.evidence)?,
                now
            ],
        )?;
        load_doubt(&self.conn, id)
    }

    /// A doubt by id.
    pub fn doubt(&self, id: Id) -> Result<Doubt> {
        load_doubt(&self.conn, id)
    }

    /// Open doubts for the review queue, oldest first.
    ///
    /// The doubts of a source in the trash wait until it is restored. When several sources
    /// propose the same new project, only the oldest doubt is listed: answering it answers
    /// the others too ([`Library::answer_doubt`]).
    pub fn open_doubts(&self) -> Result<Vec<Doubt>> {
        let columns = prefixed(DOUBT_COLUMNS, "d");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM doubt d
             LEFT JOIN curation c ON c.id = d.curation_id
             LEFT JOIN source_version v ON v.id = c.version_id
             LEFT JOIN source s ON s.id = v.source_id
             WHERE d.state = 'open' AND s.deleted_at IS NULL
             ORDER BY d.created_at, d.id"
        ))?;
        let rows = stmt.query_map([], doubt_row)?;
        let mut names = std::collections::HashSet::new();
        let mut doubts = Vec::new();
        for doubt in rows {
            let doubt = doubt?;
            if doubt.kind == DoubtKind::NewProject
                && let Some(name) = proposed_project_name(&doubt.question)
                && !names.insert(name)
            {
                continue;
            }
            doubts.push(doubt);
        }
        Ok(doubts)
    }

    /// Answers a doubt: applies the changes of the chosen option as changes by the user,
    /// with the doubt recorded on them, and returns those that changed something. For a
    /// new project, `answer.project` gives it another name, icon or colour.
    ///
    /// The answer [`OTHER_OPTION`] ([`DoubtAnswer::other`]) names other records than the
    /// proposed ones (see [`super::doubts`]); one that names only a record an option
    /// proposes is that option.
    pub fn answer_doubt(&mut self, id: Id, mut answer: DoubtAnswer) -> Result<Vec<Change>> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let doubt = load_doubt(&tx, id)?;
        if !matches!(doubt.state, DoubtState::Open | DoubtState::Skipped) {
            return Err(StorageError::Invalid(DOUBT_ALREADY_ANSWERED));
        }
        if answer.option == OTHER_OPTION {
            let resolved = match super::doubts::resolve_other(&tx, &doubt, &answer) {
                // What the doubt asks about is gone (merged or removed meanwhile): the
                // doubt no longer applies, and leaves the queue as obsolete (#148).
                Err(StorageError::Invalid(DOUBT_NO_LONGER_APPLIES)) => {
                    tx.execute(
                        "UPDATE doubt SET state = ?2 WHERE id = ?1",
                        params![id.to_string(), DoubtState::Obsolete.as_str()],
                    )?;
                    tx.commit()?;
                    return Err(StorageError::Invalid(DOUBT_NO_LONGER_APPLIES));
                }
                other => other?,
            };
            match resolved {
                super::doubts::Other::Option(key) => answer = DoubtAnswer::choose(key),
                super::doubts::Other::Records { ids, new_name } => {
                    let changes = super::doubts::answer_other(&tx, now, &doubt, ids, new_name)?;
                    tx.commit()?;
                    return Ok(changes);
                }
            }
        } else if answer.other.is_some() {
            return Err(StorageError::Invalid(
                "only the answer \"other\" names other records",
            ));
        }
        let option = doubt
            .question
            .options
            .iter()
            .find(|option| option.key == answer.option)
            .ok_or(StorageError::Invalid("no such option"))?;
        if answer.project.is_some() && doubt.kind != DoubtKind::NewProject {
            return Err(StorageError::Invalid(
                "only a new project can be renamed when answering",
            ));
        }
        let mut overrides = answer.project.clone();
        let mut applied: Vec<Option<Id>> = Vec::with_capacity(option.changes.len());
        let mut changes = Vec::new();
        // An answer taken back leaves the records it created: answering again makes new ones.
        let proposals = super::doubts::with_fresh_ids(&tx, &option.changes)?;
        for proposed in &proposals {
            let mut after = proposed.after.clone();
            if proposed.operation == Operation::Create
                && proposed.target_kind == TargetKind::Project
                && let Some(overrides) = overrides.take()
            {
                if let Some(name) = overrides.name {
                    after.insert("name".into(), name.into());
                }
                if let Some(icon) = overrides.icon {
                    after.insert("icon".into(), icon.into());
                }
                if let Some(color) = overrides.color {
                    after.insert("color".into(), color.as_str().into());
                }
            }
            let depends_on_id = match proposed.depends_on {
                Some(index) => *applied.get(index).ok_or(StorageError::Invalid(
                    "a change can only depend on an earlier one",
                ))?,
                None => match proposed.depends_on_id {
                    Some(id) => changes::load_change(&tx, id)
                        .ok()
                        .filter(|change| change.state == ChangeState::Applied)
                        .map(|change| change.id),
                    None => None,
                },
            };
            let change = NewChange {
                actor: Actor::User,
                operation: proposed.operation,
                target_kind: proposed.target_kind,
                target_id: proposed.target_id,
                after,
                evidence: proposed.evidence.clone(),
                curation_id: None,
                confidence: doubt.question.confidence,
                depends_on_id,
                source_id: None,
                reason: None,
            };
            match changes::apply(&tx, now, change, Some(id))? {
                ChangeOutcome::Applied(change) => {
                    applied.push(Some(change.id));
                    changes.push(*change);
                }
                ChangeOutcome::Skipped(_) => applied.push(None),
            }
        }
        tx.execute(
            "UPDATE doubt SET state = 'answered', answer = ?2, answered_at = ?3 WHERE id = ?1",
            params![id.to_string(), to_json(&answer)?, now],
        )?;
        if doubt.kind == DoubtKind::NewProject {
            // The id the project was created with, which is new if an earlier answer was
            // taken back.
            let created = proposals
                .iter()
                .zip(&applied)
                .find(|(proposed, _)| {
                    proposed.operation == Operation::Create
                        && proposed.target_kind == TargetKind::Project
                })
                .and_then(|(proposed, change)| Some((proposed.target_id?, (*change)?)));
            changes.extend(answer_siblings(&tx, now, &doubt, &answer, created)?);
        }
        tx.commit()?;
        Ok(changes)
    }

    /// Puts a doubt aside without answering it; it can still be answered later.
    pub fn skip_doubt(&mut self, id: Id) -> Result<Doubt> {
        self.close_doubt(id, DoubtState::Skipped)
    }

    /// Marks a doubt that no longer applies (for example, the user already merged those
    /// people).
    pub fn mark_doubt_obsolete(&mut self, id: Id) -> Result<Doubt> {
        self.close_doubt(id, DoubtState::Obsolete)
    }

    /// The runs of the curator on a version, oldest first.
    pub fn curations(&self, version_id: Id) -> Result<Vec<Curation>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {CURATION_COLUMNS} FROM curation WHERE version_id = ?1
             ORDER BY started_at, rowid"
        ))?;
        let rows = stmt.query_map([version_id.to_string()], curation_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Items first said in a version of this source (evidence `opened` whose change is
    /// applied) that are neither removed nor merged, oldest first: what an earlier run of
    /// the curator on the source found.
    pub fn items_from_source(&self, source_id: Id) -> Result<Vec<Item>> {
        let columns = prefixed(ITEM_COLUMNS, "i");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM item i
             WHERE i.removed_at IS NULL AND i.merged_into_id IS NULL
               AND {}
             ORDER BY i.created_at, i.id",
            source_changes::opened_in_source()
        ))?;
        let rows = stmt.query_map([source_id.to_string()], item_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Items first said in a version of this source whose creation the user undid (or
    /// that went with an assignment they undid): the curator does not bring them back.
    /// Items the curator took back itself (the source no longer said them) are not
    /// among them.
    pub fn undone_items_from_source(&self, source_id: Id) -> Result<Vec<Item>> {
        let columns = prefixed(ITEM_COLUMNS, "i");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM item i
             WHERE EXISTS (
                   SELECT 1 FROM evidence e
                   JOIN source_version v ON v.id = e.version_id
                   JOIN change c ON c.id = e.change_id
                   WHERE e.item_id = i.id AND v.source_id = ?1 AND e.role = 'opened'
                     AND c.state = 'undone')
               AND (SELECT ch.actor FROM change ch
                    WHERE ch.target_kind = 'item' AND ch.target_id = i.id
                      AND (ch.before IS NULL
                           OR EXISTS (SELECT 1 FROM json_each(ch.after) j
                                      WHERE j.key = 'removed_at'))
                    ORDER BY ch.rowid DESC LIMIT 1) = 'user'
             ORDER BY i.created_at, i.id"
        ))?;
        let rows = stmt.query_map([source_id.to_string()], item_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// People with a quote from a version of this source that is shown.
    pub fn source_people(&self, source_id: Id) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT e.person_id FROM evidence e
             JOIN source_version v ON v.id = e.version_id
             LEFT JOIN change c ON c.id = e.change_id
             WHERE e.person_id IS NOT NULL AND v.source_id = ?1
               AND (e.change_id IS NULL OR c.state = 'applied')",
        )?;
        let rows = stmt.query_map([source_id.to_string()], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// People that runs of the curator on any version of this source created, and whose
    /// creation is in place (they may since be merged into someone else).
    pub fn people_created_by_source(&self, source_id: Id) -> Result<Vec<Id>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT DISTINCT c.target_id FROM change c
             JOIN curation cu ON cu.id = c.curation_id
             JOIN source_version v ON v.id = cu.version_id
             WHERE v.source_id = ?1 AND c.target_kind = 'person' AND c.operation = 'create'
               AND c.state = 'applied'",
        )?;
        let rows = stmt.query_map([source_id.to_string()], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Open or skipped doubts asked by runs of the curator on any version of this source.
    pub fn pending_source_doubts(&self, source_id: Id) -> Result<Vec<Doubt>> {
        self.source_doubts(source_id, "'open', 'skipped'")
    }

    /// Answered doubts asked by runs of the curator on any version of this source, oldest
    /// first.
    pub fn answered_source_doubts(&self, source_id: Id) -> Result<Vec<Doubt>> {
        self.source_doubts(source_id, "'answered'")
    }

    /// Doubts in one of `states` (an SQL list) asked by runs on this source.
    fn source_doubts(&self, source_id: Id, states: &str) -> Result<Vec<Doubt>> {
        let columns = prefixed(DOUBT_COLUMNS, "d");
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {columns} FROM doubt d
             JOIN curation c ON c.id = d.curation_id
             JOIN source_version v ON v.id = c.version_id
             WHERE v.source_id = ?1 AND d.state IN ({states})
             ORDER BY d.created_at, d.id"
        ))?;
        let rows = stmt.query_map([source_id.to_string()], doubt_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether the user acted on an item: created it (also by answering a doubt), changed
    /// one of its fields (other than moving it to a project by answering a doubt), undid
    /// one of the curator's changes to it, or wrote a note to the curator about it. The
    /// curator never removes such an item because of what happened to a source.
    pub fn item_is_users(&self, item_id: Id) -> Result<bool> {
        source_changes::user_owned_item(&self.conn, item_id)
    }

    /// What vouches for an item, for [`crate::curator::confidence`]: the user's own hand,
    /// or the confidence the curator recorded it with and the model of that run.
    pub fn item_origin(&self, item_id: Id) -> Result<ItemOrigin> {
        let by_user: bool = self.conn.query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM change c
                 WHERE c.target_kind = 'item' AND c.target_id = ?1 AND c.actor = 'user'
                   AND c.state = 'applied' AND c.undoes_id IS NULL
                   AND (c.before IS NULL
                        OR EXISTS (SELECT 1 FROM json_each(c.after) j
                                   WHERE j.key NOT IN ('project_id', 'merged_into_id',
                                                       'removed_at')))
             )",
            [item_id.to_string()],
            |row| row.get(0),
        )?;
        let recorded: Option<(Option<f64>, Option<String>)> = self
            .conn
            .query_row(
                // The model is kept on the change: purging the source removes the run.
                "SELECT c.confidence, c.model FROM change c
                 WHERE c.target_kind = 'item' AND c.target_id = ?1 AND c.actor = 'curator'
                   AND c.operation = 'create' AND c.undoes_id IS NULL
                 ORDER BY c.rowid LIMIT 1",
                [item_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(ItemOrigin {
            by_user,
            curator: recorded.and_then(|(confidence, model)| {
                confidence.map(|confidence| (confidence, model.unwrap_or_default()))
            }),
        })
    }

    /// Whether a source other than `source_id` acted on an item: closed, updated or
    /// replaced it, adding its quote, and that change is in place. A source that stops
    /// saying such an item does not take it back: the other source still backs it.
    pub fn item_is_held_by_other_source(&self, item_id: Id, source_id: Id) -> Result<bool> {
        source_changes::item_held_by_other_source(&self.conn, item_id, source_id)
    }

    /// The curator's changes from earlier runs on a source to items first said in another
    /// source (closing an action, replacing a decision, updating an action) whose effect
    /// is in place, oldest first, with the quotes they added; `except` is the current run.
    pub fn changes_to_other_items(
        &self,
        source_id: Id,
        except: Option<Id>,
    ) -> Result<Vec<(Change, Vec<Evidence>)>> {
        let mut out = Vec::new();
        for id in source_changes::changes_to_other_items(&self.conn, source_id, except)? {
            let change = changes::load_change(&self.conn, id)?;
            let mut stmt = self.conn.prepare_cached(&format!(
                "SELECT {EVIDENCE_COLUMNS} FROM evidence e WHERE e.change_id = ?1
                 ORDER BY e.created_at, e.rowid"
            ))?;
            let quotes = stmt
                .query_map([id.to_string()], evidence_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            out.push((change, quotes));
        }
        Ok(out)
    }

    /// The change that created a record, if any.
    pub fn creation(&self, target_kind: TargetKind, target_id: Id) -> Result<Option<Change>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {CHANGE_COLUMNS} FROM change
                     WHERE target_kind = ?1 AND target_id = ?2 AND before IS NULL
                       AND undoes_id IS NULL
                     ORDER BY rowid LIMIT 1"
                ),
                params![target_kind.as_str(), target_id.to_string()],
                change_row,
            )
            .optional()?)
    }

    /// Answered doubts of a kind, oldest first.
    pub fn answered_doubts(&self, kind: DoubtKind) -> Result<Vec<Doubt>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {DOUBT_COLUMNS} FROM doubt WHERE kind = ?1 AND state = 'answered'
             ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map([kind.as_str()], doubt_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The change that assigned a source to a project and whose effect is in place, so
    /// that what the assignment brought can depend on it; `None` if the assignment is
    /// removed or was never made.
    pub fn assignment_change(&self, source_id: Id, project_id: Id) -> Result<Option<Id>> {
        changes::assignment_change(&self.conn, source_id, project_id)
    }

    /// Notes whose current version is still open and was last edited at or before
    /// `idle_since`, with no curate job queued or running: the curator seals and reads
    /// them (ADR 0009, "When it runs"). A note whose reading the user cancelled after
    /// its last edit is left out until it is edited again, as a cancelled page write is
    /// ([`Library::pages_to_write`]): the cancel left the version open (#200). Notes in the trash are left out, and so are the
    /// notes of the backlog the curator has not reached yet: they wait for their turn,
    /// oldest first ([`Library::next_backlog_source`]).
    pub fn idle_open_notes(&self, idle_since: Timestamp) -> Result<Vec<Id>> {
        let since = self.curator_since()?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.id FROM source s
             JOIN source_version v ON v.source_id = s.id
                 AND v.number = (SELECT MAX(number) FROM source_version WHERE source_id = s.id)
             WHERE s.kind = 'note' AND s.deleted_at IS NULL
               AND v.sealed_at IS NULL AND v.edited_at <= ?1
               AND NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate' AND j.target_id = s.id
                                   AND j.state IN ('queued', 'running'))
               AND NOT EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate' AND j.target_id = s.id
                                   AND j.state = 'cancelled' AND j.updated_at >= v.edited_at)
               AND (s.created_at >= ?2
                    OR EXISTS (SELECT 1 FROM job j WHERE j.kind = 'curate' AND j.target_id = s.id))
             ORDER BY v.edited_at, s.id",
        )?;
        let rows = stmt.query_map(params![idle_since, since], |row| id_column(row, 0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn close_doubt(&mut self, id: Id, state: DoubtState) -> Result<Doubt> {
        let doubt = load_doubt(&self.conn, id)?;
        if !matches!(doubt.state, DoubtState::Open | DoubtState::Skipped) {
            return Err(StorageError::Invalid(DOUBT_ALREADY_ANSWERED));
        }
        self.conn.execute(
            "UPDATE doubt SET state = ?2 WHERE id = ?1",
            params![id.to_string(), state.as_str()],
        )?;
        load_doubt(&self.conn, id)
    }
}
