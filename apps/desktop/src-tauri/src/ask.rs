//! *Ask* (#432): a question about the user's meetings and notes, answered with its
//! sources by the model of the `answers` task, and the conversations kept.
//!
//! A question runs on a blocking thread, and the library is locked only to gather and to
//! keep, never during the call ([`trama_core::answer::conversation`]). One question at a
//! time. *Cancel* raises a flag: the answer of the call under way, which ends within the
//! client's timeouts, is dropped and the command rejects with `cancelled`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tauri::AppHandle;
use trama_core::answer::Scope;
use trama_core::answer::conversation::{
    self, ConversationRow, ConversationView, ask_in_conversation,
};
use trama_core::embed::Meaning;
use trama_core::jobs::{JobError, SharedLibrary, lock};
use trama_core::providers::{self, ClientConfig, Keychain, SecretStore};
use trama_core::storage::{Id, Library, ModelTask, StorageError};

use crate::command::{
    CommandError, CommandResult, NOT_FOUND, blocking, core, parse_id, with_library,
};

/// A question is already being answered.
pub const ASK_RUNNING: &str = "ask_running";
/// The question has no text.
pub const EMPTY_QUESTION: &str = "empty_text";
/// The user cancelled the question.
pub const ASK_CANCELLED: &str = crate::model_check::MODEL_CHECK_CANCELLED;

/// The flag that stops the question being answered, while one is.
static RUNNING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// The one slot for a question, given back when this is dropped: also when answering
/// panics, or the next question would find the slot taken until Trama is started again.
#[derive(Debug)]
struct Slot {
    stop: Arc<AtomicBool>,
}

impl Slot {
    /// Whether the user cancelled the question.
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *RUNNING.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Takes the one slot for a question; `ask_running` when a question is being answered.
fn start() -> CommandResult<Slot> {
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    if running.is_some() {
        return Err(CommandError::new(ASK_RUNNING));
    }
    let stop = Arc::new(AtomicBool::new(false));
    *running = Some(Arc::clone(&stop));
    Ok(Slot { stop })
}

fn cancel() {
    if let Some(stop) = RUNNING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        stop.store(true, Ordering::SeqCst);
    }
}

fn job_code(err: &JobError) -> CommandError {
    if err.code == "stopped" {
        return CommandError::new(ASK_CANCELLED);
    }
    // Codes only: never the question or the reply.
    trama_core::diagnostic!("WARN", "a question was not answered: {}", err.code);
    CommandError::code_of(err.code.clone())
}

fn not_found(err: StorageError) -> CommandError {
    match err {
        StorageError::NotFound { .. } => CommandError::new(NOT_FOUND),
        err => CommandError::storage(&err),
    }
}

/// Asks `question` in `conversation`, or in a new conversation about `project` (every
/// source when `None`), and returns the conversation with its answer.
fn ask(
    library: &SharedLibrary,
    secrets: Arc<dyn SecretStore>,
    config: ClientConfig,
    conversation: Option<Id>,
    project: Option<Id>,
    question: &str,
) -> CommandResult<ConversationView> {
    if question.trim().is_empty() {
        return Err(CommandError::new(EMPTY_QUESTION));
    }
    // Without a model, a key or room in the budget, it fails before taking the slot.
    let model = providers::task_client(
        &lock(library),
        secrets.as_ref(),
        ModelTask::Answers,
        config.clone(),
    )
    .map_err(|err| job_code(&err.into()))?
    .recording_usage(Arc::clone(library));
    let slot = start()?;
    let scope = project.map_or(Scope::Everything, Scope::Project);
    // By meaning too, when the vectors of a model for Embeddings are ready (#432).
    let meaning = Meaning::new(secrets, config);
    let id = ask_in_conversation(
        library,
        &model,
        Some(&meaning),
        conversation,
        scope,
        question,
        &|| slot.stopped(),
    )
    .map_err(|err| job_code(&err))?;
    conversation::conversation_view(&lock(library), id)
        .map_err(not_found)?
        .ok_or(CommandError::new(NOT_FOUND))
}

fn get(library: &Library, id: Id) -> CommandResult<ConversationView> {
    conversation::conversation_view(library, id)
        .map_err(not_found)?
        .ok_or(CommandError::new(NOT_FOUND))
}

fn parse_optional(id: Option<String>) -> CommandResult<Option<Id>> {
    id.as_deref().map(parse_id).transpose()
}

/// Asks a question with the model of the *Answers* task: in a kept conversation (a
/// follow-up, in that conversation's scope), or in a new one about a project or every
/// source. Resolves to the conversation with the new answer; a question for which
/// nothing was found is kept without a model call. Rejects with `cancelled` when the user
/// cancels it, `ask_running` while another is answered, `no_model_for_task` without a
/// model, and the provider's code when the provider fails.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn ask_question(
    app: AppHandle,
    conversation_id: Option<String>,
    project_id: Option<String>,
    question: String,
) -> CommandResult<ConversationView> {
    let conversation = parse_optional(conversation_id)?;
    let project = parse_optional(project_id)?;
    blocking(app, move |app| {
        let library = core(app)?.library.clone();
        ask(
            &library,
            Arc::new(Keychain),
            ClientConfig::default(),
            conversation,
            project,
            &question,
        )
    })
    .await
}

/// Stops the question being answered: its answer is dropped. Nothing when none is.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn cancel_question() {
    cancel();
}

/// The kept conversations, the one with the latest question first.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_conversations(app: AppHandle) -> CommandResult<Vec<ConversationRow>> {
    with_library(app, |library| Ok(conversation::conversation_rows(library)?)).await
}

/// A kept conversation with its questions and answers; `not_found` when it is unknown.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_conversation(app: AppHandle, id: String) -> CommandResult<ConversationView> {
    let id = parse_id(&id)?;
    with_library(app, move |library| get(library, id)).await
}

/// Deletes a kept conversation for good; `not_found` when it is unknown.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn delete_conversation(app: AppHandle, id: String) -> CommandResult<()> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        library.delete_conversation(id).map_err(not_found)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::providers::MemorySecrets;

    use crate::test_support::test_library;

    fn shared() -> (tempfile::TempDir, SharedLibrary) {
        let (dir, library) = test_library();
        (dir, Arc::new(Mutex::new(library)))
    }

    #[test]
    fn without_a_model_for_answers_nothing_is_asked_or_kept() {
        let (_dir, library) = shared();
        let err = ask(
            &library,
            Arc::new(MemorySecrets::new()),
            ClientConfig::default(),
            None,
            None,
            "When does Atlas ship?",
        )
        .unwrap_err();
        assert_eq!(err.code(), "no_model_for_task");
        assert!(lock(&library).conversations().unwrap().is_empty());
        let err = ask(
            &library,
            Arc::new(MemorySecrets::new()),
            ClientConfig::default(),
            None,
            None,
            "  ",
        )
        .unwrap_err();
        assert_eq!(err.code(), EMPTY_QUESTION);
    }

    #[test]
    fn one_question_at_a_time_and_a_cancel_raises_its_flag() {
        let slot = start().unwrap();
        assert_eq!(start().unwrap_err().code(), ASK_RUNNING);
        cancel();
        assert!(slot.stopped());
        // The slot is free again once its guard is dropped, as it is when answering panics.
        drop(slot);
        let again = start().unwrap();
        assert!(!again.stopped());
        drop(again);
        // A cancel with nothing running does nothing.
        cancel();
        assert_eq!(
            job_code(&JobError::stopped()).code(),
            crate::model_check::MODEL_CHECK_CANCELLED
        );
    }

    #[test]
    fn an_unknown_conversation_is_not_found() {
        let (_dir, mut library) = test_library();
        let unknown = Id::now_v7();
        assert_eq!(get(&library, unknown), Err(CommandError::new(NOT_FOUND)));
        assert_eq!(
            library.delete_conversation(unknown).map_err(not_found),
            Err(CommandError::new(NOT_FOUND))
        );
        assert_eq!(
            parse_optional(Some("x".into())),
            Err(CommandError::new("invalid_id"))
        );
        assert_eq!(parse_optional(None), Ok(None));
    }
}
