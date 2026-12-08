//! Tests of the panel of the icon: its clicks, what it shows and its commands. Where it
//! goes is tested with `desk.rs`.

use super::*;
use crate::activity::Processing;
use crate::tray::{Latest, Model, Row};
use trama_core::storage::{Id, JobKind};

#[test]
fn a_click_opens_the_panel_and_a_second_click_closes_it() {
    let start = Instant::now();
    let mut toggle = Toggle::default();
    // Closed: the click opens it.
    toggle.pressed(false, start);
    assert_eq!(toggle.released(false), Click::Opens);

    // Open: the press takes the focus, which hides the panel, before or after the
    // press arrives; either way the release does not open it again.
    let later = start + Duration::from_secs(5);
    toggle.pressed(true, later);
    toggle.blurred(later);
    assert_eq!(toggle.released(false), Click::Closes);

    toggle.blurred(later);
    toggle.pressed(false, later + Duration::from_millis(20));
    assert_eq!(toggle.released(false), Click::Closes);

    // And the click after that opens it.
    let again = later + Duration::from_secs(1);
    toggle.pressed(false, again);
    assert_eq!(toggle.released(false), Click::Opens);
}

#[test]
fn a_click_long_after_the_panel_closed_by_itself_opens_it() {
    let start = Instant::now();
    let mut toggle = Toggle::default();
    // A click elsewhere closed it; the click on the icon comes a moment later.
    toggle.blurred(start);
    toggle.pressed(false, start + PRESS_AFTER_BLUR + Duration::from_millis(1));
    assert_eq!(toggle.released(false), Click::Opens);
    // A release with no press (the press is not always sent) opens it too, and closes
    // a panel that is open.
    assert_eq!(toggle.released(false), Click::Opens);
    assert_eq!(toggle.released(true), Click::Closes);
}

#[test]
fn a_long_press_on_the_icon_still_closes_the_panel() {
    let start = Instant::now();
    let mut toggle = Toggle::default();
    toggle.blurred(start);
    toggle.pressed(false, start + Duration::from_millis(10));
    // Released seconds later: the press decided.
    assert_eq!(toggle.released(false), Click::Closes);
}

#[test]
fn a_double_click_leaves_the_panel_open() {
    let start = Instant::now();
    let mut toggle = Toggle::default();
    // The first click opens the panel.
    toggle.pressed(false, start);
    assert_eq!(toggle.released(false), Click::Opens);
    // The second press takes the focus from the panel, which hides it: its release
    // shows the panel again.
    toggle.blurred(start + Duration::from_millis(120));
    toggle.pressed_again();
    assert_eq!(toggle.released(false), Click::Opens);

    // When that press left the panel on screen, the release leaves it there.
    toggle.pressed_again();
    assert_eq!(toggle.released(true), Click::Keeps);

    // A double click on an open panel closes it with the first click and opens it again
    // with the second.
    let later = start + Duration::from_secs(5);
    toggle.blurred(later);
    toggle.pressed(false, later + Duration::from_millis(20));
    assert_eq!(toggle.released(false), Click::Closes);
    toggle.pressed_again();
    assert_eq!(toggle.released(false), Click::Opens);

    // The click after a double click is a click like any other: it closes the panel.
    toggle.pressed(true, later + Duration::from_secs(1));
    assert_eq!(toggle.released(true), Click::Closes);
}

fn job(kind: JobKind, running: bool, progress: Option<f32>) -> Processing {
    Processing {
        kind,
        target_id: Id::now_v7(),
        running,
        retrying: false,
        paused: false,
        progress,
    }
}

fn row(title: &str, job: Processing) -> Row {
    Row {
        job_id: Id::now_v7(),
        meeting_id: job.target_id,
        title: title.to_owned(),
        occurred_at: Some(1_000),
        job,
    }
}

#[test]
fn the_panel_shows_what_the_menu_shows() {
    let mut retrying = job(JobKind::Summarize, false, None);
    retrying.retrying = true;
    let transcribing = row("Weekly sync", job(JobKind::Transcribe, true, Some(0.625)));
    let latest = Latest {
        id: Id::now_v7(),
        title: String::new(),
        occurred_at: 2_000,
    };
    let model = Model {
        recording: true,
        shortcut: Some("Control+Alt+KeyR".into()),
        processing: vec![
            transcribing.clone(),
            row("", job(JobKind::Transcribe, true, None)),
            row("", job(JobKind::Summarize, true, None)),
            row("", job(JobKind::Transcribe, false, None)),
            row("", retrying),
        ],
        meetings: vec![latest.clone()],
        locale: "it".into(),
    };
    let state = state_of(&model);
    assert_eq!(state.locale, "it");
    assert_eq!(state.shortcut.as_deref(), Some("Control+Alt+KeyR"));
    let shown: Vec<_> = state
        .processing
        .iter()
        .map(|job| (job.state, job.percent))
        .collect();
    assert_eq!(
        shown,
        [
            ("transcribing", Some(62)),
            ("transcribing", None),
            ("summarizing", None),
            ("waiting", None),
            ("retrying", None),
        ]
    );
    assert_eq!(
        state.processing[0],
        TrayPanelJob {
            meeting_id: transcribing.meeting_id.to_string(),
            title: "Weekly sync".into(),
            occurred_at: Some(1_000),
            state: "transcribing",
            percent: Some(62),
        }
    );
    assert_eq!(
        state.meetings,
        [TrayPanelMeeting {
            id: latest.id.to_string(),
            title: String::new(),
            occurred_at: 2_000,
        }]
    );
}

#[test]
fn the_state_uses_the_frontend_names() {
    let model = Model {
        recording: false,
        shortcut: None,
        processing: vec![row("A", job(JobKind::Transcribe, true, Some(0.1)))],
        meetings: Vec::new(),
        locale: "en".into(),
    };
    let json = serde_json::to_value(state_of(&model)).unwrap();
    assert!(json["shortcut"].is_null());
    assert_eq!(json["processing"][0]["occurredAt"], 1_000);
    assert_eq!(json["processing"][0]["percent"], 10);
    assert!(json["processing"][0]["meetingId"].is_string());
}

#[test]
fn an_entry_runs_what_its_entry_of_the_menu_runs() {
    let entry = |json: &str| serde_json::from_str::<TrayPanelEntry>(json).unwrap();
    assert_eq!(entry(r#"{"kind":"record"}"#).command(), Ok(Command::Record));
    assert_eq!(
        entry(r#"{"kind":"newNote"}"#).command(),
        Ok(Command::NewNote)
    );
    assert_eq!(entry(r#"{"kind":"open"}"#).command(), Ok(Command::Open));
    assert_eq!(
        entry(r#"{"kind":"settings"}"#).command(),
        Ok(Command::Settings)
    );
    assert_eq!(entry(r#"{"kind":"quit"}"#).command(), Ok(Command::Quit));
    let id = Id::now_v7();
    assert_eq!(
        entry(&format!(r#"{{"kind":"meeting","id":"{id}"}}"#)).command(),
        Ok(Command::Meeting(id))
    );
    // An id that is not one runs nothing.
    assert_eq!(
        entry(r#"{"kind":"meeting","id":"nope"}"#).command(),
        Err(crate::command::CommandError::new(
            crate::command::INVALID_ID
        ))
    );
}

/// Without the window (Linux, or before it is made) the commands change nothing and do
/// not fail; the page's height is kept for when the window is there.
#[test]
fn without_its_window_the_commands_find_nothing_to_act_on() {
    let app = tauri::test::mock_app();
    app.manage(Panel::default());
    let handle = app.handle().clone();
    assert_eq!(
        tray_panel_state(app.state::<Panel>()),
        TrayPanelState::default()
    );
    fit_tray_panel(handle.clone(), app.state::<Panel>(), f64::NAN);
    fit_tray_panel(handle.clone(), app.state::<Panel>(), -4.0);
    assert_eq!(*lock(&app.state::<Panel>().height), None);
    fit_tray_panel(handle.clone(), app.state::<Panel>(), 356.0);
    assert_eq!(*lock(&app.state::<Panel>().height), Some(356.0));
    close_tray_panel(handle.clone());
    panel_lost_focus(&handle);
    // Not a click away from an open panel: nothing to remember.
    assert_eq!(lock(&app.state::<Panel>().toggle).blurred_at, None);
}
