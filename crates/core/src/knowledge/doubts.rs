//! Answering the doubts (ADR 0009, "Doubts"): the user's answer checked and applied, or
//! taken back, and the doubts each touched, so a client drops or brings back exactly those
//! cards. The cards themselves are [`super::views::doubts`].

use serde::Deserialize;

use super::edits::{clean_name, valid_icon};
use crate::storage::{
    CHOSEN_RECORD_REMOVED, DOUBT_ALREADY_ANSWERED, DOUBT_NO_LONGER_APPLIES, DoubtAnswer, Id,
    Library, NAME_TAKEN, OtherAnswer, ProjectColor, ProjectOverrides, StorageError,
};

/// Why an answer was refused. The text of each variant is the code the interface
/// translates; a storage error keeps its own text.
#[derive(Debug, thiserror::Error)]
pub enum DoubtError {
    /// A name left empty once cleaned.
    #[error("empty_name")]
    EmptyName,
    /// Not a Phosphor icon name.
    #[error("invalid_icon")]
    InvalidIcon,
    /// Not one of the project colours.
    #[error("invalid_color")]
    InvalidColor,
    /// A person or project of another answer is not an id.
    #[error("invalid_id")]
    InvalidId,
    /// The card is out of date: the doubt was answered, no longer applies, or a record
    /// chosen is gone. The client reads the doubts again rather than asking to try again.
    #[error("doubt_changed")]
    Changed,
    /// The name of a new person or project is someone's already (#148).
    #[error("name_taken")]
    NameTaken,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// "Yes, but": the name, icon and colour the user gives a new project, as the client
/// sends them.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ProjectOverridesInput {
    pub name: Option<String>,
    pub icon: Option<String>,
    #[cfg_attr(feature = "specta", specta(type = Option<crate::knowledge::views::unions::ProjectColor>))]
    pub color: Option<String>,
}

/// Another person or project than those proposed (#148): existing ones and a new one, as
/// the client sends them.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OtherAnswerInput {
    #[serde(default)]
    pub ids: Vec<String>,
    pub new_name: Option<String>,
}

/// A name cleaned, refused when nothing is left.
fn name(name: Option<String>) -> Result<Option<String>, DoubtError> {
    match name {
        Some(name) => {
            let name = clean_name(&name);
            if name.is_empty() {
                return Err(DoubtError::EmptyName);
            }
            Ok(Some(name))
        }
        None => Ok(None),
    }
}

fn overrides(input: ProjectOverridesInput) -> Result<ProjectOverrides, DoubtError> {
    let name = name(input.name)?;
    if let Some(icon) = &input.icon
        && !valid_icon(icon)
    {
        return Err(DoubtError::InvalidIcon);
    }
    let color = input
        .color
        .map(|color| color.parse::<ProjectColor>())
        .transpose()
        .map_err(|_| DoubtError::InvalidColor)?;
    Ok(ProjectOverrides {
        name,
        icon: input.icon,
        color,
    })
}

fn other_answer(input: OtherAnswerInput) -> Result<OtherAnswer, DoubtError> {
    let ids = input
        .ids
        .iter()
        .map(|id| Id::parse_str(id).map_err(|_| DoubtError::InvalidId))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(OtherAnswer {
        ids,
        new_name: name(input.new_name)?,
        created_id: None,
    })
}

fn answer_error(err: StorageError) -> DoubtError {
    match err {
        StorageError::Invalid(
            DOUBT_ALREADY_ANSWERED | DOUBT_NO_LONGER_APPLIES | CHOSEN_RECORD_REMOVED,
        ) => DoubtError::Changed,
        StorageError::Invalid(NAME_TAKEN) => DoubtError::NameTaken,
        err => DoubtError::Storage(err),
    }
}

/// Answers a doubt with one of its options; for a new project, maybe with another name,
/// icon or colour. The option `other` names other people or projects (#148). Returns the
/// doubts answered: this one, then those answered with it (the same new project proposed
/// for other sources), oldest first.
pub fn answer(
    library: &mut Library,
    id: Id,
    option: &str,
    project: Option<ProjectOverridesInput>,
    other: Option<OtherAnswerInput>,
) -> Result<Vec<Id>, DoubtError> {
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
        .map_err(answer_error)?;
    let mut ids = vec![id];
    ids.extend(library.doubts_answered_with(id)?);
    Ok(ids)
}

/// Takes an answer back: its changes are undone and the doubt is open again, with those
/// answered with it. Returns the doubts opened again: this one, then the others, oldest
/// first.
pub fn unanswer(library: &mut Library, id: Id) -> Result<Vec<Id>, DoubtError> {
    let mut ids = vec![id];
    ids.extend(library.doubts_answered_with(id)?);
    library.unanswer_doubt(id)?;
    Ok(ids)
}
