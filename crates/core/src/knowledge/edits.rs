//! The user's edits of the knowledge (ADR 0009, "What the user can do"): renaming and
//! restyling a project, renaming a person and adding a name of theirs, merging two
//! projects or two people, closing an action by hand or opening it again, the notes for
//! the curator, linking a source to a project and taking it out, and the user's own
//! profile.
//!
//! Every edit is a change by the user ([`Library::apply_change`]), so it shows in the
//! history and can be undone. Each returns the change it made, the one *Undo* undoes, or
//! `None` when the values were already in place. An edit the rules refuse is an
//! [`EditError`]; nothing is written then.

use serde_json::{Value, json};

use super::{is_not_found, live_person, live_project};
use crate::storage::{
    Actor, Change, Fields, Id, ItemKind, ItemState, Library, NewChange, Person, Project,
    ProjectColor, StorageError, TargetKind,
};

/// Longest project or person name kept, in characters.
pub const MAX_NAME_CHARS: usize = 80;

/// Longest Phosphor icon name accepted.
pub const MAX_ICON_CHARS: usize = 48;

/// Longest note for the curator kept, in characters.
pub const MAX_NOTE_CHARS: usize = 2_000;

/// Most other names kept for the user (their profile).
pub const MAX_ALIASES: usize = 12;

/// Why an edit was refused. The text of each variant is the code the interface
/// translates (`project_not_found`, `empty_name`, …); a storage error keeps its own text.
#[derive(Debug, thiserror::Error)]
pub enum EditError {
    /// The project is unknown to the rule that reads it, removed or merged into another.
    #[error("project_not_found")]
    ProjectNotFound,
    /// The person is removed or merged into someone else.
    #[error("person_not_found")]
    PersonNotFound,
    /// The item is not an action, or it is removed or merged.
    #[error("action_not_found")]
    ActionNotFound,
    /// The project, person or item a note would be about is gone, or is none of those.
    #[error("target_not_found")]
    TargetNotFound,
    /// The note is removed.
    #[error("note_not_found")]
    NoteNotFound,
    /// The source is unknown or in the trash.
    #[error("source_not_found")]
    SourceNotFound,
    /// A name left empty once cleaned (only the user may have no name).
    #[error("empty_name")]
    EmptyName,
    /// Not a Phosphor icon name.
    #[error("invalid_icon")]
    InvalidIcon,
    /// Not one of the project colours.
    #[error("invalid_color")]
    InvalidColor,
    /// A note left empty once cleaned.
    #[error("empty_note")]
    EmptyNote,
    /// A project merged into itself.
    #[error("same_project")]
    SameProject,
    /// A person merged into themselves.
    #[error("same_person")]
    SamePerson,
    /// The user can't be merged into someone else (others can be merged into the user).
    #[error("cannot_merge_me")]
    CannotMergeMe,
    /// The merge changed nothing.
    #[error("nothing_to_merge")]
    NothingToMerge,
    /// A note written, or removed, changed nothing.
    #[error("nothing_to_change")]
    NothingToChange,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// A name as the user typed it, on one line, without surrounding spaces, at most
/// [`MAX_NAME_CHARS`] long.
pub fn clean_name(name: &str) -> String {
    let line = name.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(MAX_NAME_CHARS).collect()
}

/// A Phosphor icon name: lowercase words joined by hyphens.
pub fn valid_icon(icon: &str) -> bool {
    !icon.is_empty()
        && icon.len() <= MAX_ICON_CHARS
        && icon.split('-').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// A project the user can still edit: neither removed nor merged.
fn editable_project(library: &Library, id: Id) -> Result<Project, EditError> {
    let project = library.project(id)?;
    if project.removed_at.is_some() || project.merged_into_id.is_some() {
        return Err(EditError::ProjectNotFound);
    }
    Ok(project)
}

/// A person the user can still edit: neither removed nor merged.
fn editable_person(library: &Library, id: Id) -> Result<Person, EditError> {
    let person = library.person(id)?;
    if person.removed_at.is_some() || person.merged_into_id.is_some() {
        return Err(EditError::PersonNotFound);
    }
    Ok(person)
}

/// Applies a change by the user: the change made, or `None` when nothing changed.
fn apply(library: &mut Library, change: NewChange) -> Result<Option<Change>, EditError> {
    Ok(library.apply_change(change)?.applied())
}

/// Renames a project, or changes its icon or colour. Returns the change to undo, or
/// `None` when the values were already in place.
pub fn update_project(
    library: &mut Library,
    id: Id,
    name: Option<&str>,
    icon: Option<&str>,
    color: Option<&str>,
) -> Result<Option<Change>, EditError> {
    editable_project(library, id)?;
    let mut fields = Fields::new();
    if let Some(name) = name {
        let name = clean_name(name);
        if name.is_empty() {
            return Err(EditError::EmptyName);
        }
        fields.insert("name".into(), name.into());
    }
    if let Some(icon) = icon {
        if !valid_icon(icon) {
            return Err(EditError::InvalidIcon);
        }
        fields.insert("icon".into(), icon.into());
    }
    if let Some(color) = color {
        let color: ProjectColor = color.parse().map_err(|_| EditError::InvalidColor)?;
        fields.insert("color".into(), color.as_str().into());
    }
    if fields.is_empty() {
        return Ok(None);
    }
    apply(
        library,
        NewChange::update(Actor::User, TargetKind::Project, id, fields),
    )
}

/// The aliases of `into` with the name and aliases of `merged` added (but not the name
/// `into` already has), as the list a change writes.
fn merged_aliases(into_name: &str, into: &[String], merged_name: &str, merged: &[String]) -> Value {
    let mut names: Vec<String> = into.to_vec();
    names.push(merged_name.to_owned());
    names.extend(merged.iter().cloned());
    names.retain(|name| !name.trim().is_empty() && name.to_lowercase() != into_name.to_lowercase());
    json!(names)
}

/// Merges one project or person into another and gives the target the merged one's
/// names as aliases, in one transaction: both changes are written, or neither. Undoing
/// the merge undoes the aliases too. Returns the merge.
fn merge(
    library: &mut Library,
    kind: TargetKind,
    (id, merged_name, merged_aliases_list): (Id, &str, &[String]),
    (into, into_name, into_aliases): (Id, &str, &[String]),
) -> Result<Change, EditError> {
    library.transaction(|library| {
        let merge = library
            .apply_change(NewChange::merge(Actor::User, kind, id, into))?
            .applied()
            .ok_or(EditError::NothingToMerge)?;
        let mut aliases = Fields::new();
        aliases.insert(
            "aliases".into(),
            merged_aliases(into_name, into_aliases, merged_name, merged_aliases_list),
        );
        library.apply_change(
            NewChange::update(Actor::User, kind, into, aliases).depending_on(merge.id),
        )?;
        Ok(merge)
    })
}

/// Merges a project into another one: its items and sources are read as the other's, and
/// its name becomes an alias of the other. Undoing the merge undoes the alias too.
/// Returns the merge, the change to undo.
pub fn merge_project(library: &mut Library, id: Id, into: Id) -> Result<Change, EditError> {
    if id == into {
        return Err(EditError::SameProject);
    }
    let merged = editable_project(library, id)?;
    let target = editable_project(library, into)?;
    merge(
        library,
        TargetKind::Project,
        (id, &merged.name, &merged.aliases),
        (into, &target.name, &target.aliases),
    )
}

/// Renames a person or changes their role. Returns the change to undo, or `None` when the
/// values were already in place.
pub fn update_person(
    library: &mut Library,
    id: Id,
    name: Option<&str>,
    role: Option<&str>,
) -> Result<Option<Change>, EditError> {
    let person = editable_person(library, id)?;
    let mut fields = Fields::new();
    if let Some(name) = name {
        let name = clean_name(name);
        // Only the user may stay without a name.
        if name.is_empty() && !person.is_me {
            return Err(EditError::EmptyName);
        }
        fields.insert("name".into(), name.into());
    }
    if let Some(role) = role {
        fields.insert("role".into(), clean_name(role).into());
    }
    if fields.is_empty() {
        return Ok(None);
    }
    apply(
        library,
        NewChange::update(Actor::User, TargetKind::Person, id, fields),
    )
}

/// Adds another name a person goes by. Returns the change to undo, or `None` when the
/// name is already theirs.
pub fn add_person_alias(
    library: &mut Library,
    id: Id,
    alias: &str,
) -> Result<Option<Change>, EditError> {
    let person = editable_person(library, id)?;
    let alias = clean_name(alias);
    if alias.is_empty() {
        return Err(EditError::EmptyName);
    }
    let known = |name: &String| name.to_lowercase() == alias.to_lowercase();
    if known(&person.name) || person.aliases.iter().any(known) {
        return Ok(None);
    }
    let mut aliases = person.aliases.clone();
    aliases.push(alias);
    let mut fields = Fields::new();
    fields.insert("aliases".into(), json!(aliases));
    apply(
        library,
        NewChange::update(Actor::User, TargetKind::Person, id, fields),
    )
}

/// Merges a person into another one: their actions and quotes are read as the other's,
/// and their name becomes an alias of the other. The user can't be merged into someone
/// else (others can be merged into the user). Returns the merge, the change to undo.
pub fn merge_person(library: &mut Library, id: Id, into: Id) -> Result<Change, EditError> {
    if id == into {
        return Err(EditError::SamePerson);
    }
    let merged = editable_person(library, id)?;
    if merged.is_me {
        return Err(EditError::CannotMergeMe);
    }
    let target = editable_person(library, into)?;
    merge(
        library,
        TargetKind::Person,
        (id, &merged.name, &merged.aliases),
        (into, &target.name, &target.aliases),
    )
}

/// Closes an action by hand (`closed by you`), or opens it again. Returns the change to
/// undo, or `None` when it already was in that state.
pub fn close_action(
    library: &mut Library,
    id: Id,
    closed: bool,
) -> Result<Option<Change>, EditError> {
    let item = library.item(id)?.item;
    if item.kind != ItemKind::Action || item.removed_at.is_some() || item.merged_into_id.is_some() {
        return Err(EditError::ActionNotFound);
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
    apply(library, change)
}

/// A note as the user typed it: without surrounding spaces, at most [`MAX_NOTE_CHARS`].
fn clean_note(text: &str) -> Result<String, EditError> {
    let text: String = text.trim().chars().take(MAX_NOTE_CHARS).collect();
    if text.is_empty() {
        return Err(EditError::EmptyNote);
    }
    Ok(text)
}

/// Writes a note for the curator about a project, a person (merges followed) or an item
/// that is not removed. Returns the change to undo; its target is the new note.
pub fn add_note(
    library: &mut Library,
    kind: TargetKind,
    id: Id,
    text: &str,
) -> Result<Change, EditError> {
    let exists = match kind {
        TargetKind::Project => live_project(library, id)?.is_some(),
        TargetKind::Person => live_person(library, id)?.is_some(),
        TargetKind::Item => library
            .item(id)
            .is_ok_and(|entry| entry.item.removed_at.is_none()),
        _ => false,
    };
    if !exists {
        return Err(EditError::TargetNotFound);
    }
    let text = clean_note(text)?;
    apply(library, NewChange::note(kind, id, &text))?.ok_or(EditError::NothingToChange)
}

/// A note that is not removed.
fn live_note(library: &Library, id: Id) -> Result<(), EditError> {
    if library.curator_note(id)?.removed_at.is_some() {
        return Err(EditError::NoteNotFound);
    }
    Ok(())
}

/// Changes the text of a note. Returns the change to undo, or `None` when the text is the
/// same.
pub fn edit_note(library: &mut Library, id: Id, text: &str) -> Result<Option<Change>, EditError> {
    live_note(library, id)?;
    let mut fields = Fields::new();
    fields.insert("text".into(), clean_note(text)?.into());
    apply(
        library,
        NewChange::update(Actor::User, TargetKind::CuratorNote, id, fields),
    )
}

/// Removes a note. Returns the change to undo.
pub fn remove_note(library: &mut Library, id: Id) -> Result<Change, EditError> {
    live_note(library, id)?;
    apply(
        library,
        NewChange::remove(Actor::User, TargetKind::CuratorNote, id),
    )?
    .ok_or(EditError::NothingToChange)
}

/// A source that is not in the trash ([`Library::live_source`]).
fn live_source(library: &Library, id: Id) -> Result<(), EditError> {
    match library.live_source(id) {
        Ok(_) => Ok(()),
        Err(err) if is_not_found(&err) => Err(EditError::SourceNotFound),
        Err(err) => Err(err.into()),
    }
}

/// A project the user can link a source to: neither removed nor merged.
fn linkable_project(library: &Library, id: Id) -> Result<Id, EditError> {
    match editable_project(library, id) {
        Ok(project) => Ok(project.id),
        Err(EditError::Storage(err)) if is_not_found(&err) => Err(EditError::ProjectNotFound),
        Err(err) => Err(err),
    }
}

/// Links a source to a project. Returns the change to undo, or `None` when it already
/// belongs to it (merges followed).
pub fn assign(
    library: &mut Library,
    source_id: Id,
    project_id: Id,
) -> Result<Option<Change>, EditError> {
    live_source(library, source_id)?;
    let project_id = linkable_project(library, project_id)?;
    for assignment in library.assignments(source_id)? {
        if live_project(library, assignment.project_id)?.is_some_and(|p| p.id == project_id) {
            return Ok(None);
        }
    }
    apply(
        library,
        NewChange::assign(Actor::User, source_id, project_id, None),
    )
}

/// Takes a source out of a project, and out of the projects merged into it, in one
/// transaction. Returns the change to undo (undoing it undoes them all), or `None` when it
/// did not belong to it.
pub fn unassign(
    library: &mut Library,
    source_id: Id,
    project_id: Id,
) -> Result<Option<Change>, EditError> {
    live_source(library, source_id)?;
    library.transaction(|library| {
        let mut first: Option<Change> = None;
        for assignment in library.assignments(source_id)? {
            if live_project(library, assignment.project_id)?.is_none_or(|p| p.id != project_id) {
                continue;
            }
            let mut change = NewChange::unassign(Actor::User, assignment.id);
            if let Some(first) = &first {
                change = change.depending_on(first.id);
            }
            if let Some(applied) = apply(library, change)?
                && first.is_none()
            {
                first = Some(applied);
            }
        }
        Ok(first)
    })
}

/// The other names as typed: each on one line, without blanks, the name itself and
/// repeats (ignoring case), at most [`MAX_ALIASES`].
fn clean_aliases(name: &str, aliases: &[String]) -> Vec<String> {
    let mut seen = vec![name.to_lowercase()];
    let mut kept = Vec::new();
    for alias in aliases {
        let alias = clean_name(alias);
        let folded = alias.to_lowercase();
        if alias.is_empty() || seen.contains(&folded) {
            continue;
        }
        seen.push(folded);
        kept.push(alias);
        if kept.len() == MAX_ALIASES {
            break;
        }
    }
    kept
}

/// Saves the user's name, role and other names (Settings › Profile, the onboarding) as
/// one change by the user. The name may stay empty. Returns the change to undo, or
/// `None` when nothing changed; other names in another order are the same.
pub fn update_profile(
    library: &mut Library,
    name: &str,
    role: &str,
    aliases: &[String],
) -> Result<Option<Change>, EditError> {
    let me = library.me()?;
    let name = clean_name(name);
    let role = clean_name(role);
    let aliases = clean_aliases(&name, aliases);
    let mut fields = Fields::new();
    if name != me.name {
        fields.insert("name".into(), name.into());
    }
    if role != me.role {
        fields.insert("role".into(), role.into());
    }
    let mut sorted = aliases.clone();
    sorted.sort_by_key(|alias| alias.to_lowercase());
    let mut current = me.aliases.clone();
    current.sort_by_key(|alias| alias.to_lowercase());
    if sorted != current {
        fields.insert("aliases".into(), json!(aliases));
    }
    if fields.is_empty() {
        return Ok(None);
    }
    apply(
        library,
        NewChange::update(Actor::User, TargetKind::Person, me.id, fields),
    )
}
