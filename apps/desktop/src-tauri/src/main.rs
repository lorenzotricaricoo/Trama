// Prevents an additional console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Started as the PDF reader's child process: read one file, answer and exit, before
    // anything of the app (window, library, settings, logs) is touched.
    if let Some(code) = trama_core::document::pdf::run_child_if_asked() {
        std::process::exit(code);
    }
    trama_desktop::run();
}
