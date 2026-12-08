//! Tests of the panel of the notification-area icon.

use super::*;
use crate::activity::Processing;
use crate::tray::{Latest, Model, Row};
use trama_core::storage::{Id, JobKind};

/// A 1920×1080 screen with a 48 px taskbar on `edge`.
fn work(edge: &str) -> Area {
    match edge {
        "bottom" => area(0, 0, 1920, 1032),
        "top" => area(0, 48, 1920, 1032),
        "left" => area(48, 0, 1872, 1080),
        "right" => area(0, 0, 1872, 1080),
        _ => area(0, 0, 1920, 1080),
    }
}

fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
    Area {
        x,
        y,
        width,
        height,
    }
}

const SIZE: (i32, i32) = (320, 400);
const GAP: i32 = 12;

/// Whether the panel at `at` is inside `work`, with the margin around it.
fn inside(at: (i32, i32), work: Area) -> bool {
    at.0 >= work.x + GAP
        && at.1 >= work.y + GAP
        && at.0 + SIZE.0 <= work.x + work.width - GAP
        && at.1 + SIZE.1 <= work.y + work.height - GAP
}

#[test]
fn the_panel_sits_above_the_icon_over_a_taskbar_at_the_bottom() {
    let icon = area(1700, 1044, 24, 24);
    let at = place(icon, work("bottom"), SIZE, GAP);
    // Centred on the icon, ending a margin above the taskbar.
    assert_eq!(at, (1712 - 160, 1032 - 12 - 400));
    assert!(inside(at, work("bottom")));
}

#[test]
fn the_panel_stays_on_screen_when_the_icon_is_near_the_corner() {
    // The last icon before the clock, at the right end of the taskbar.
    let icon = area(1880, 1044, 24, 24);
    let at = place(icon, work("bottom"), SIZE, GAP);
    assert_eq!(at, (1920 - 12 - 320, 1032 - 12 - 400));
    assert!(inside(at, work("bottom")));
}

#[test]
fn the_panel_is_next_to_the_taskbar_on_any_edge() {
    // At the top: below the taskbar, under the icon.
    let at = place(area(1700, 12, 24, 24), work("top"), SIZE, GAP);
    assert_eq!(at, (1712 - 160, 48 + 12));
    assert!(inside(at, work("top")));
    // On the left: beside it, ending above the icon.
    let at = place(area(12, 900, 24, 24), work("left"), SIZE, GAP);
    assert_eq!(at, (48 + 12, 900 - 12 - 400));
    assert!(inside(at, work("left")));
    // On the right, with the icon near the top: beside it, as high as it fits.
    let at = place(area(1884, 100, 24, 24), work("right"), SIZE, GAP);
    assert_eq!(at, (1872 - 12 - 320, 12));
    assert!(inside(at, work("right")));
}

#[test]
fn the_panel_is_right_above_an_icon_inside_the_work_area() {
    // In the overflow of hidden icons, which opens above the taskbar.
    let icon = area(1600, 940, 24, 24);
    let at = place(icon, work("bottom"), SIZE, GAP);
    assert_eq!(at, (1612 - 160, 940 - 12 - 400));
    assert!(inside(at, work("bottom")));
}

#[test]
fn the_panel_follows_the_screen_the_icon_is_on() {
    // A second screen to the left of the main one, at 150%: its own work area, and a
    // panel of 320×400 logical pixels there.
    let work = area(-2880, 0, 2880, 1728);
    let size = (480, 600);
    let at = place(area(-1200, 1740, 36, 36), work, size, 18);
    assert_eq!(at, (-1182 - 240, 1728 - 18 - 600));
    // Near the edge the two screens share, it stays on the icon's.
    let at = place(area(-200, 1740, 36, 36), work, size, 18);
    assert_eq!(at, (-18 - 480, 1728 - 18 - 600));
}

#[test]
fn a_panel_too_large_for_the_screen_keeps_its_top_left_corner_inside() {
    let small = area(0, 0, 300, 200);
    let at = place(area(280, 210, 16, 16), small, SIZE, GAP);
    assert_eq!(at, (12, 12));
}

#[test]
fn the_height_is_the_content_within_what_the_screen_can_show() {
    // Until the page says it.
    assert_eq!(height_for(None, 1032.0), DEFAULT_HEIGHT);
    assert_eq!(height_for(Some(356.0), 1032.0), 356.0);
    // A long list on a small screen: the page scrolls.
    assert_eq!(height_for(Some(900.0), 720.0), 720.0 - 2.0 * MARGIN);
    // Never a sliver, whatever the page says.
    assert_eq!(height_for(Some(3.0), 1032.0), MIN_HEIGHT);
    assert_eq!(height_for(Some(900.0), 60.0), MIN_HEIGHT);
}

#[test]
fn a_click_opens_the_panel_and_a_second_click_closes_it() {
    let start = Instant::now();
    let mut toggle = Toggle::default();
    // Closed: the click opens it.
    toggle.pressed(false, start);
    assert!(toggle.released(false));

    // Open: the press takes the focus, which hides the panel, before or after the
    // press arrives; either way the release does not open it again.
    let later = start + Duration::from_secs(5);
    toggle.pressed(true, later);
    toggle.blurred(later);
    assert!(!toggle.released(false));

    toggle.blurred(later);
    toggle.pressed(false, later + Duration::from_millis(20));
    assert!(!toggle.released(false));

    // And the click after that opens it.
    let again = later + Duration::from_secs(1);
    toggle.pressed(false, again);
    assert!(toggle.released(false));
}

#[test]
fn a_click_long_after_the_panel_closed_by_itself_opens_it() {
    let start = Instant::now();
    let mut toggle = Toggle::default();
    // A click elsewhere closed it; the click on the icon comes a moment later.
    toggle.blurred(start);
    toggle.pressed(false, start + PRESS_AFTER_BLUR + Duration::from_millis(1));
    assert!(toggle.released(false));
    // A release with no press (the press is not always sent) opens it too, and closes
    // a panel that is open.
    assert!(toggle.released(false));
    assert!(!toggle.released(true));
}

#[test]
fn a_long_press_on_the_icon_still_closes_the_panel() {
    let start = Instant::now();
    let mut toggle = Toggle::default();
    toggle.blurred(start);
    toggle.pressed(false, start + Duration::from_millis(10));
    // Released seconds later: the press decided.
    assert!(!toggle.released(false));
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

/// Without the window (macOS, Linux, or before it is made) the commands change nothing
/// and do not fail; the page's height is kept for when the window is there.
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
