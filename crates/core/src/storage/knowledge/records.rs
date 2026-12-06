//! The records of phase 2 knowledge and the stored enums they use.

use serde::{Deserialize, Serialize};

use super::super::changes::Fields;
use super::super::{Id, StorageError, Timestamp};
// For the links of the docs.
#[cfg(doc)]
use super::super::Library;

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
