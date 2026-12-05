//! Bridge between the core's meeting summaries and the frontend: Tauri commands to read a
//! summary, generate it again and edit the title. Generation runs as a `summarize` job,
//! so its progress and failures arrive through the `job` event (see `jobs.rs`).

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use trama_core::jobs::lock;
use trama_core::storage::{Id, KeyPoint, Library, Source, Summary, TitleOrigin};

use crate::command::{CommandResult, parse_id, with_core, with_library};
use crate::jobs::JobPayload;

/// A key point as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct KeyPointPayload {
    pub text: String,
    /// Position in the recording, in milliseconds, when known.
    pub at_ms: Option<i64>,
}

impl From<&KeyPoint> for KeyPointPayload {
    fn from(point: &KeyPoint) -> Self {
        Self {
            text: point.text.clone(),
            at_ms: point.at_ms,
        }
    }
}

/// The newest summary of a source as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SummaryPayload {
    pub id: String,
    pub version_id: String,
    pub title: String,
    pub body: String,
    pub key_points: Vec<KeyPointPayload>,
    pub language: String,
    pub model: String,
    pub prompt_version: String,
    pub created_at: i64,
}

impl From<&Summary> for SummaryPayload {
    fn from(summary: &Summary) -> Self {
        Self {
            id: summary.id.to_string(),
            version_id: summary.version_id.to_string(),
            title: summary.title.clone(),
            body: summary.body.clone(),
            key_points: summary.key_points.iter().map(Into::into).collect(),
            language: summary.language.clone(),
            model: summary.model.clone(),
            prompt_version: summary.prompt_version.clone(),
            created_at: summary.created_at,
        }
    }
}

/// The title of a source and who gave it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TitlePayload {
    pub source_id: String,
    pub title: String,
    /// `auto` (from the summary) or `user`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::TitleOrigin))]
    pub title_origin: &'static str,
}

impl From<&Source> for TitlePayload {
    fn from(source: &Source) -> Self {
        Self {
            source_id: source.id.to_string(),
            title: source.title.clone(),
            title_origin: source.title_origin.as_str(),
        }
    }
}

/// The newest summary of the source's current version, if there is one. A source in the
/// trash is `not_found` (`Library::live_source`), as for every command here.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn source_summary(
    app: AppHandle,
    source_id: String,
) -> CommandResult<Option<SummaryPayload>> {
    let id = parse_id(&source_id)?;
    with_library(app, move |library| {
        library.live_source(id)?;
        let summary = library.latest_summary(id)?;
        Ok(summary.as_ref().map(Into::into))
    })
    .await
}

/// Generates the summary again; the job reports its progress through the `job` event.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn regenerate_summary(app: AppHandle, source_id: String) -> CommandResult<JobPayload> {
    let id = parse_id(&source_id)?;
    with_core(app, move |_, core| {
        lock(&core.library).live_source(id)?;
        let job = trama_core::summary::regenerate(&core.runner, id)?;
        Ok(JobPayload::new(&job, None))
    })
    .await
}

/// A key point as the user edited it.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct KeyPointInput {
    pub text: String,
    pub at_ms: Option<i64>,
}

/// Stores the user's edit of the summary and its key points. Empty key points are
/// dropped; the generated summary stays in the history.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn edit_summary(
    app: AppHandle,
    source_id: String,
    body: String,
    key_points: Vec<KeyPointInput>,
) -> CommandResult<SummaryPayload> {
    let points: Vec<(String, Option<i64>)> = key_points
        .into_iter()
        .map(|point| (point.text, point.at_ms))
        .collect();
    let (body, points) = trama_core::summary::edited(&body, &points);
    let id = parse_id(&source_id)?;
    with_library(app, move |library| {
        library.live_source(id)?;
        let summary = library.edit_summary(id, &body, &points)?;
        Ok((&summary).into())
    })
    .await
}

/// Sets the title written by the user, which summaries never replace. An empty title
/// gives the title back to the summaries.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn set_source_title(
    app: AppHandle,
    source_id: String,
    title: String,
) -> CommandResult<TitlePayload> {
    let id = parse_id(&source_id)?;
    with_library(app, move |library| rename_source(library, id, &title)).await
}

/// Sets the title of a source that is not in the trash (see [`set_source_title`]).
fn rename_source(library: &mut Library, id: Id, title: &str) -> CommandResult<TitlePayload> {
    library.live_source(id)?;
    // On one line and as long as any title at most.
    let title = trama_core::storage::title_line(title);
    let source = if title.is_empty() {
        library.reset_title(id)
    } else {
        library.set_title(id, &title, TitleOrigin::User)
    }?;
    Ok((&source).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::storage::SourceKind;

    #[test]
    fn a_meeting_title_has_the_same_character_limit_as_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let meeting = library.create_meeting("it", 7).unwrap();
        let allowed = "🎧".repeat(200);
        let title = format!("  {allowed}x  ");
        assert_eq!(
            rename_source(&mut library, meeting.id, &title)
                .unwrap()
                .title,
            allowed
        );
        assert_eq!(library.source(meeting.id).unwrap().title, allowed);
    }

    #[test]
    fn a_source_in_the_trash_cannot_be_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let note = library.create_note("Kickoff", "x").unwrap();
        assert_eq!(
            rename_source(&mut library, note.id, " Nuovo ")
                .unwrap()
                .title,
            "Nuovo"
        );

        library.trash(note.id).unwrap();
        let err = rename_source(&mut library, note.id, "Altro").map(|_| ());
        assert_eq!(err, Err(crate::command::CommandError::new("not_found")));
        assert_eq!(library.source(note.id).unwrap().title, "Nuovo");
    }

    #[test]
    fn payloads_use_the_frontend_names() {
        let summary = Summary {
            id: Id::now_v7(),
            version_id: Id::now_v7(),
            title: "Lancio".into(),
            body: "Corpo".into(),
            key_points: vec![
                KeyPoint::at("Data fissata", 65_000),
                KeyPoint::new("Prezzo"),
            ],
            language: "it".into(),
            model: "cheap-model".into(),
            prompt_version: "summary-v1".into(),
            created_at: 7,
        };
        let json = serde_json::to_value(SummaryPayload::from(&summary)).unwrap();
        assert_eq!(json["versionId"], summary.version_id.to_string());
        assert_eq!(json["keyPoints"][0]["atMs"], 65_000);
        assert!(json["keyPoints"][1]["atMs"].is_null());
        assert_eq!(json["promptVersion"], "summary-v1");
        assert_eq!(json["createdAt"], 7);

        let source = Source {
            id: Id::now_v7(),
            kind: SourceKind::Meeting,
            title: "Mio titolo".into(),
            title_origin: TitleOrigin::User,
            language: Some("it".into()),
            occurred_at: 0,
            created_at: 0,
            updated_at: 0,
            deleted_at: None,
        };
        let json = serde_json::to_value(TitlePayload::from(&source)).unwrap();
        assert_eq!(json["sourceId"], source.id.to_string());
        assert_eq!(json["titleOrigin"], "user");
    }
}
