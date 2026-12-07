//! The settings kept in the library (meeting language, audio retention, usage), the
//! audio held back, and the month's spend on language models.

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use trama_core::jobs::lock;
use trama_core::storage::{
    AudioRetention, BudgetStatus, HeldAudio, Library, LibrarySettings, RetentionImpact,
    SettingsError, UsageSettings,
};

use crate::command::{CommandError, CommandResult, blocking, core};

use super::{AUDIO_DELETION_UNCONFIRMED, INVALID_SETTING, storage_code};

/// The library settings, as the frontend sees them. Amounts are in millionths of the
/// currency unit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LibrarySettingsPayload {
    pub meeting_language: String,
    /// `never`, `7_days`, `30_days` or `always`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::Retention))]
    pub audio_retention: String,
    pub currency: String,
    pub monthly_budget_micros: Option<u64>,
    pub warn_percent: u8,
    pub enforce_budget: bool,
}

impl From<LibrarySettings> for LibrarySettingsPayload {
    fn from(settings: LibrarySettings) -> Self {
        Self {
            meeting_language: settings.meeting_language,
            audio_retention: settings.audio_retention.as_str().to_owned(),
            currency: settings.usage.currency,
            monthly_budget_micros: settings.usage.monthly_budget_micros,
            warn_percent: settings.usage.warn_percent,
            enforce_budget: settings.usage.enforce_budget,
        }
    }
}

impl TryFrom<LibrarySettingsPayload> for LibrarySettings {
    type Error = CommandError;

    fn try_from(payload: LibrarySettingsPayload) -> Result<Self, Self::Error> {
        let audio_retention: AudioRetention = payload
            .audio_retention
            .parse()
            .map_err(|_| CommandError::new(INVALID_SETTING))?;
        Ok(Self {
            meeting_language: payload.meeting_language,
            audio_retention,
            usage: UsageSettings {
                currency: payload.currency,
                monthly_budget_micros: payload.monthly_budget_micros,
                warn_percent: payload.warn_percent,
                enforce_budget: payload.enforce_budget,
            },
        })
    }
}

/// The settings kept in the library.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn library_settings(app: AppHandle) -> CommandResult<LibrarySettingsPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        let settings = lock(&core.library)
            .library_settings()
            .map_err(storage_code)?;
        Ok(settings.into())
    })
    .await
}

/// Stores the settings kept in the library and returns them as stored.
///
/// A change of audio retention that would delete audio the user already has is refused
/// with [`AUDIO_DELETION_UNCONFIRMED`] unless `confirm_audio_deletion` says the user
/// confirmed it. Once a new retention is stored it applies to every meeting, including
/// the audio on hold, and the runner looks for audio to delete right away.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn set_library_settings(
    app: AppHandle,
    settings: LibrarySettingsPayload,
    confirm_audio_deletion: Option<bool>,
) -> CommandResult<LibrarySettingsPayload> {
    blocking(app, move |app| {
        let settings = LibrarySettings::try_from(settings)?;
        let core = core(app)?;
        let (stored, retention_changed) = store_library_settings(
            &mut lock(&core.library),
            &settings,
            confirm_audio_deletion.unwrap_or(false),
        )?;
        if retention_changed {
            core.runner.request_sweep();
        }
        Ok(stored.into())
    })
    .await
}

/// Stores the library settings with the core's audio retention rules
/// (`Library::store_library_settings`), as the codes the interface translates.
fn store_library_settings(
    library: &mut Library,
    settings: &LibrarySettings,
    confirmed: bool,
) -> CommandResult<(LibrarySettings, bool)> {
    library
        .store_library_settings(settings, confirmed)
        .map_err(|err| match err {
            SettingsError::AudioDeletionUnconfirmed => {
                CommandError::new(AUDIO_DELETION_UNCONFIRMED)
            }
            SettingsError::Storage(err) => storage_code(err),
        })
}

/// What a retention setting would delete of the audio that exists now.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct RetentionImpactPayload {
    /// Recordings whose audio would be deleted right away.
    pub delete_now: u32,
    /// Recordings whose audio would be deleted when their period ends.
    pub delete_later: u32,
    /// Days the setting keeps audio after the transcription; absent for "always".
    pub days: Option<u32>,
}

impl RetentionImpactPayload {
    pub(super) fn new(impact: RetentionImpact, retention: AudioRetention) -> Self {
        Self {
            delete_now: impact.delete_now,
            delete_later: impact.delete_later,
            days: retention.days(),
        }
    }
}

/// What changing the audio retention to `retention` would delete, so the interface can
/// ask before.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn audio_retention_impact(
    app: AppHandle,
    retention: String,
) -> CommandResult<RetentionImpactPayload> {
    blocking(app, move |app| {
        let retention: AudioRetention = retention
            .parse()
            .map_err(|_| CommandError::new(INVALID_SETTING))?;
        let core = core(app)?;
        let impact = lock(&core.library)
            .audio_retention_impact(retention)
            .map_err(storage_code)?;
        Ok(RetentionImpactPayload::new(impact, retention))
    })
    .await
}

/// Audio recorded before audio retention existed, kept until the user confirms.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HeldAudioPayload {
    pub count: u32,
    /// What the current setting would delete of it.
    pub impact: RetentionImpactPayload,
}

fn held_payload(library: &Library) -> CommandResult<HeldAudioPayload> {
    let HeldAudio { count, impact } = library.held_audio().map_err(storage_code)?;
    let retention = library
        .library_settings()
        .map_err(storage_code)?
        .audio_retention;
    Ok(HeldAudioPayload {
        count,
        impact: RetentionImpactPayload::new(impact, retention),
    })
}

/// The audio on hold, and what the current setting would delete of it.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn held_audio(app: AppHandle) -> CommandResult<HeldAudioPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        held_payload(&lock(&core.library))
    })
    .await
}

/// Applies the audio retention to the audio on hold, after the user confirmed; returns
/// what is left on hold (nothing).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn apply_retention_to_held_audio(app: AppHandle) -> CommandResult<HeldAudioPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        let held = {
            let mut library = lock(&core.library);
            let released = library.release_audio_holds().map_err(storage_code)?;
            trama_core::diagnostic!(
                "INFO",
                "audio retention now applies to {released} meetings recorded before"
            );
            held_payload(&library)?
        };
        core.runner.request_sweep();
        Ok(held)
    })
    .await
}

/// The month's spend on language models against the budget.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct BudgetPayload {
    /// Start of the month (UTC milliseconds).
    pub period_start: i64,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub spent_micros: u64,
    /// Requests whose model had no price: the real spend is higher.
    pub unpriced_requests: u64,
    pub budget_micros: Option<u64>,
    pub warn_percent: u8,
    pub enforce: bool,
    /// `no_budget`, `ok`, `warning` or `exceeded`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::BudgetState))]
    pub state: &'static str,
}

impl From<BudgetStatus> for BudgetPayload {
    fn from(status: BudgetStatus) -> Self {
        Self {
            period_start: status.period_start,
            requests: status.totals.requests,
            input_tokens: status.totals.input_tokens,
            output_tokens: status.totals.output_tokens,
            spent_micros: status.totals.cost_micros,
            unpriced_requests: status.totals.unpriced_requests,
            budget_micros: status.budget_micros,
            warn_percent: status.warn_percent,
            enforce: status.enforce,
            state: status.state.as_str(),
        }
    }
}

/// The month's spend on language models against the budget.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn budget_status(app: AppHandle) -> CommandResult<BudgetPayload> {
    blocking(app, |app| {
        let core = core(app)?;
        let status = lock(&core.library).budget_status().map_err(storage_code)?;
        Ok(status.into())
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::command::STORAGE;

    /// A library with one transcribed meeting that still has its audio.
    fn library_with_audio(dir: &Path) -> Library {
        use trama_core::storage::{MeetingStatus, NewSegment, NewTrack, Role};
        let mut library = Library::open(dir).unwrap();
        let mut settings = library.library_settings().unwrap();
        settings.audio_retention = AudioRetention::Always;
        library.set_library_settings(&settings).unwrap();
        let id = library.create_meeting("it", 0).unwrap().id;
        library
            .add_track(
                id,
                &NewTrack {
                    role: Role::Me,
                    audio_path: Library::meeting_audio_dir(id).join("me.wav"),
                    timing_path: None,
                    device: None,
                },
            )
            .unwrap();
        library
            .set_meeting_status(id, MeetingStatus::Processing, None)
            .unwrap();
        library
            .complete_transcription(
                id,
                "engine",
                &[NewSegment {
                    role: Role::Me,
                    start_ms: 0,
                    end_ms: 1,
                    text: "ciao".into(),
                }],
            )
            .unwrap();
        library
    }

    #[test]
    fn deleting_existing_audio_needs_a_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = library_with_audio(dir.path());
        let mut never = library.library_settings().unwrap();
        never.audio_retention = AudioRetention::Never;

        assert_eq!(
            store_library_settings(&mut library, &never, false).unwrap_err(),
            AUDIO_DELETION_UNCONFIRMED
        );
        assert_eq!(
            library.library_settings().unwrap().audio_retention,
            AudioRetention::Always
        );

        // Other settings save as usual while the retention stays.
        let mut currency = library.library_settings().unwrap();
        currency.usage.currency = "EUR".into();
        let (_, changed) = store_library_settings(&mut library, &currency, false).unwrap();
        assert!(!changed);

        let never = LibrarySettings {
            audio_retention: AudioRetention::Never,
            ..library.library_settings().unwrap()
        };
        let (stored, changed) = store_library_settings(&mut library, &never, true).unwrap();
        assert!(changed);
        assert_eq!(stored.audio_retention, AudioRetention::Never);
        assert_eq!(stored.usage.currency, "EUR");
        assert_eq!(library.audio_due_for_deletion().unwrap().len(), 1);

        // Keeping more deletes nothing: no confirmation needed.
        let mut always = stored.clone();
        always.audio_retention = AudioRetention::Always;
        assert!(store_library_settings(&mut library, &always, false).is_ok());
    }

    /// B14: when the audio on hold can't be released, the new retention is not stored
    /// either.
    #[test]
    fn a_retention_whose_holds_cannot_be_released_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = library_with_audio(dir.path());
        let database =
            rusqlite::Connection::open(dir.path().join(trama_core::storage::DATABASE_FILE))
                .unwrap();
        database
            .execute_batch(
                "UPDATE meeting SET audio_on_hold = 1;
                 CREATE TRIGGER test_refuse BEFORE UPDATE OF audio_on_hold ON meeting
                 BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
            )
            .unwrap();

        let mut days = library.library_settings().unwrap();
        days.audio_retention = AudioRetention::Days30;
        days.usage.currency = "JPY".into();
        assert_eq!(
            store_library_settings(&mut library, &days, true).unwrap_err(),
            STORAGE
        );
        let settings = library.library_settings().unwrap();
        assert_eq!(settings.audio_retention, AudioRetention::Always);
        assert_ne!(settings.usage.currency, "JPY");
        let held: i64 = database
            .query_row(
                "SELECT COUNT(*) FROM meeting WHERE audio_on_hold = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(held, 1);
    }
}
