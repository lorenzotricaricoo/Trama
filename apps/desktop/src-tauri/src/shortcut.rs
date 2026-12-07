//! The global shortcut that starts and stops recording from any app, without opening the
//! window (⌥⌘R by default, chosen in Settings › Recording).
//!
//! A shortcut is refused before it is registered when macOS or Trama already uses it
//! (`shortcut_reserved`), and when the system does not let Trama register it
//! (`shortcut_taken`); the previous one then stays. A stored shortcut that cannot be
//! registered at start is reported to Settings, so the user can pick another.

use std::sync::{Mutex, PoisonError};

use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::command::{CommandError, CommandResult};

/// Error codes of this module; the interface translates them.
pub mod error_code {
    /// macOS or Trama already uses the shortcut.
    pub const RESERVED: &str = "shortcut_reserved";
    /// The system did not let Trama register the shortcut (another app may hold it).
    pub const TAKEN: &str = "shortcut_taken";
}

/// Shortcuts of macOS and of Trama's own menus, as the core stores them. Choosing one of
/// them would hide the action it already runs, everywhere.
const RESERVED: &[&str] = &[
    // Spotlight, Finder search, input sources, emoji, app switcher.
    "Super+Space",
    "Alt+Super+Space",
    "Control+Space",
    "Control+Alt+Space",
    "Control+Super+Space",
    "Super+Backquote",
    "Shift+Super+Backquote",
    // Screenshots and recordings.
    "Shift+Super+Digit3",
    "Shift+Super+Digit4",
    "Shift+Super+Digit5",
    "Shift+Super+Digit6",
    "Control+Shift+Super+Digit3",
    "Control+Shift+Super+Digit4",
    // Session, windows and the Dock.
    "Control+Super+KeyQ",
    "Shift+Super+KeyQ",
    "Alt+Shift+Super+KeyQ",
    "Control+Super+KeyF",
    "Alt+Super+KeyD",
    "Alt+Super+KeyH",
    "Alt+Super+KeyW",
    "Alt+Super+KeyM",
    // Text editing and Go › Go to Folder.
    "Shift+Super+KeyZ",
    "Shift+Super+KeyG",
];

/// Whether macOS or Trama already uses `shortcut` (stored as `Modifier+…+Code`). Every
/// shortcut with ⌘ as its only modifier is taken: apps use them all (⌘N, ⌘K, ⌘Q, ⌘,…).
pub fn is_reserved(shortcut: &str) -> bool {
    let parts: Vec<&str> = shortcut.split('+').collect();
    let command_only = parts.len() == 2 && parts[0] == "Super";
    command_only || RESERVED.contains(&shortcut)
}

/// The registered shortcut and why the stored one could not be registered, if it could
/// not.
#[derive(Default)]
pub struct GlobalShortcut {
    registered: Mutex<Option<String>>,
    error: Mutex<Option<&'static str>>,
}

impl GlobalShortcut {
    /// Why the stored shortcut is not listening, for Settings.
    pub fn error(&self) -> Option<&'static str> {
        *self.error.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The shortcut listening now, if any.
    pub fn registered(&self) -> Option<String> {
        self.registered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Registers `shortcut` to start and stop recording.
fn register<R: Runtime>(app: &AppHandle<R>, shortcut: &str) -> CommandResult<()> {
    app.global_shortcut()
        .on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                crate::recording::toggle(app);
            }
        })
        .map_err(|_| {
            trama_core::diagnostic!("WARN", "cannot register the global shortcut");
            CommandError::new(error_code::TAKEN)
        })
}

/// Registers the stored shortcut at start. A failure is kept for Settings, never fatal.
pub fn start<R: Runtime>(app: &AppHandle<R>, shortcut: &str) {
    let state = app.state::<GlobalShortcut>();
    let result = register(app, shortcut);
    *state.error.lock().unwrap_or_else(PoisonError::into_inner) =
        result.err().map(|_| error_code::TAKEN);
    if state.error().is_none() {
        *state
            .registered
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(shortcut.to_owned());
    }
}

/// Listens for `shortcut` instead of the current one, then runs `save`. If the shortcut is
/// reserved or cannot be registered, or `save` fails, the current one stays.
pub fn replace<R: Runtime>(
    app: &AppHandle<R>,
    shortcut: &str,
    save: impl FnOnce() -> CommandResult<()>,
) -> CommandResult<()> {
    swap(
        &AppKeys(app),
        &app.state::<GlobalShortcut>(),
        shortcut,
        save,
    )
}

/// What [`swap`] needs from the system: the global-shortcut plugin in the app, a fake in
/// the tests, which have no running app to register with.
trait Keys {
    fn register(&self, shortcut: &str) -> CommandResult<()>;
    fn unregister(&self, shortcut: &str);
}

struct AppKeys<'a, R: Runtime>(&'a AppHandle<R>);

impl<R: Runtime> Keys for AppKeys<'_, R> {
    fn register(&self, shortcut: &str) -> CommandResult<()> {
        register(self.0, shortcut)
    }

    fn unregister(&self, shortcut: &str) {
        if self.0.global_shortcut().unregister(shortcut).is_err() {
            trama_core::diagnostic!("WARN", "cannot unregister the global shortcut");
        }
    }
}

/// [`replace`], with the system's shortcuts behind `keys`.
fn swap(
    keys: &impl Keys,
    state: &GlobalShortcut,
    shortcut: &str,
    save: impl FnOnce() -> CommandResult<()>,
) -> CommandResult<()> {
    if is_reserved(shortcut) {
        return Err(CommandError::new(error_code::RESERVED));
    }
    let current = state.registered();
    if current.as_deref() == Some(shortcut) {
        return save();
    }
    if let Some(old) = &current {
        keys.unregister(old);
    }
    let restore = || {
        if let Some(old) = &current
            && keys.register(old).is_err()
        {
            *state
                .registered
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = None;
        }
    };
    if let Err(code) = keys.register(shortcut) {
        restore();
        return Err(code);
    }
    if let Err(code) = save() {
        keys.unregister(shortcut);
        restore();
        return Err(code);
    }
    *state
        .registered
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(shortcut.to_owned());
    *state.error.lock().unwrap_or_else(PoisonError::into_inner) = None;
    Ok(())
}

/// The shortcut as a menu accelerator (the same names as the core's, which the menu
/// parser reads), to show it next to Record Meeting in the menu bar item.
pub fn accelerator(shortcut: &str) -> Option<String> {
    trama_core::config::is_valid_shortcut(shortcut).then(|| shortcut.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

    #[test]
    fn the_default_shortcut_is_free_and_parses() {
        let default = trama_core::config::DEFAULT_GLOBAL_SHORTCUT;
        assert!(!is_reserved(default));
        let parsed = Shortcut::from_str(default).unwrap();
        let modifiers = if cfg!(target_os = "macos") {
            Modifiers::ALT | Modifiers::SUPER
        } else {
            Modifiers::CONTROL | Modifiers::ALT
        };
        assert!(parsed.matches(modifiers, Code::KeyR));
    }

    #[test]
    fn every_stored_key_parses_as_a_global_shortcut() {
        for key in [
            "KeyA",
            "Digit0",
            "F5",
            "F20",
            "Space",
            "Minus",
            "Equal",
            "BracketLeft",
            "BracketRight",
            "Backslash",
            "Semicolon",
            "Quote",
            "Comma",
            "Period",
            "Slash",
            "Backquote",
        ] {
            let shortcut = format!("Control+Alt+Shift+Super+{key}");
            assert!(
                trama_core::config::is_valid_shortcut(&shortcut),
                "{shortcut}"
            );
            assert!(Shortcut::from_str(&shortcut).is_ok(), "{shortcut}");
            assert!(
                muda::accelerator::Accelerator::from_str(&shortcut).is_ok(),
                "{shortcut} as an accelerator"
            );
        }
    }

    #[test]
    fn system_and_app_shortcuts_are_reserved() {
        for shortcut in [
            "Super+KeyN",
            "Super+KeyQ",
            "Super+Comma",
            "Super+Space",
            "Shift+Super+Digit4",
            "Control+Super+KeyQ",
            "Control+Space",
        ] {
            assert!(is_reserved(shortcut), "{shortcut}");
        }
        for shortcut in [
            "Alt+Super+KeyR",
            "Control+Shift+KeyM",
            "Shift+Super+KeyR",
            "Control+Alt+KeyN",
        ] {
            assert!(!is_reserved(shortcut), "{shortcut}");
        }
    }

    /// The system's shortcuts, as a list of the registered ones; a shortcut in `refused`
    /// can't be registered.
    #[derive(Default)]
    struct FakeKeys {
        registered: Mutex<Vec<String>>,
        refused: Vec<&'static str>,
    }

    impl Keys for FakeKeys {
        fn register(&self, shortcut: &str) -> CommandResult<()> {
            if self.refused.contains(&shortcut) {
                return Err(CommandError::new(error_code::TAKEN));
            }
            self.registered.lock().unwrap().push(shortcut.to_owned());
            Ok(())
        }

        fn unregister(&self, shortcut: &str) {
            self.registered.lock().unwrap().retain(|s| s != shortcut);
        }
    }

    impl FakeKeys {
        fn listening(&self) -> Vec<String> {
            self.registered.lock().unwrap().clone()
        }
    }

    const OLD: &str = "Alt+Super+KeyR";
    const NEW: &str = "Control+Shift+KeyM";

    /// The state of an app listening for [`OLD`] through `keys`.
    fn listening_for_old(keys: &FakeKeys) -> GlobalShortcut {
        keys.register(OLD).unwrap();
        let state = GlobalShortcut::default();
        *state.registered.lock().unwrap() = Some(OLD.to_owned());
        state
    }

    #[test]
    fn a_new_shortcut_replaces_the_old_one_once_saved() {
        let keys = FakeKeys::default();
        let state = listening_for_old(&keys);
        *state.error.lock().unwrap() = Some(error_code::TAKEN);
        let mut saved = false;
        swap(&keys, &state, NEW, || {
            saved = true;
            Ok(())
        })
        .unwrap();
        assert!(saved);
        assert_eq!(keys.listening(), [NEW]);
        assert_eq!(state.registered().as_deref(), Some(NEW));
        assert_eq!(state.error(), None);
    }

    #[test]
    fn the_shortcut_already_in_use_is_saved_without_touching_the_keys() {
        let keys = FakeKeys::default();
        let state = listening_for_old(&keys);
        // Registering it again would be refused: the app would stop listening for it.
        let keys = FakeKeys {
            registered: Mutex::new(keys.listening()),
            refused: vec![OLD],
        };
        let mut saved = false;
        swap(&keys, &state, OLD, || {
            saved = true;
            Ok(())
        })
        .unwrap();
        assert!(saved);
        assert_eq!(keys.listening(), [OLD]);
        assert_eq!(state.registered().as_deref(), Some(OLD));
    }

    #[test]
    fn the_old_shortcut_comes_back_when_the_new_one_cannot_be_registered() {
        let keys = FakeKeys {
            refused: vec![NEW],
            ..FakeKeys::default()
        };
        let state = listening_for_old(&keys);
        let result = swap(&keys, &state, NEW, || {
            panic!("saved a shortcut not listening")
        });
        assert_eq!(result, Err(CommandError::new(error_code::TAKEN)));
        assert_eq!(keys.listening(), [OLD]);
        assert_eq!(state.registered().as_deref(), Some(OLD));
    }

    #[test]
    fn the_old_shortcut_comes_back_when_saving_fails() {
        let keys = FakeKeys::default();
        let state = listening_for_old(&keys);
        let result = swap(&keys, &state, NEW, || Err(CommandError::new("storage")));
        assert_eq!(result, Err(CommandError::new("storage")));
        assert_eq!(keys.listening(), [OLD], "the new one is let go");
        assert_eq!(state.registered().as_deref(), Some(OLD));
    }

    /// If even the old one can't be registered again, nothing is said to listen.
    #[test]
    fn nothing_listens_when_the_old_shortcut_cannot_come_back() {
        let keys = FakeKeys {
            refused: vec![NEW, OLD],
            ..FakeKeys::default()
        };
        keys.registered.lock().unwrap().push(OLD.to_owned());
        let state = GlobalShortcut::default();
        *state.registered.lock().unwrap() = Some(OLD.to_owned());
        assert!(swap(&keys, &state, NEW, || Ok(())).is_err());
        assert!(keys.listening().is_empty());
        assert_eq!(state.registered(), None);
    }

    #[test]
    fn a_reserved_shortcut_changes_nothing() {
        let keys = FakeKeys::default();
        let state = listening_for_old(&keys);
        let result = swap(&keys, &state, "Super+KeyN", || panic!("saved"));
        assert_eq!(result, Err(CommandError::new(error_code::RESERVED)));
        assert_eq!(keys.listening(), [OLD]);
        assert_eq!(state.registered().as_deref(), Some(OLD));
    }

    #[test]
    fn every_reserved_shortcut_is_a_valid_one() {
        for shortcut in RESERVED {
            assert!(
                trama_core::config::is_valid_shortcut(shortcut),
                "{shortcut}"
            );
        }
    }
}
