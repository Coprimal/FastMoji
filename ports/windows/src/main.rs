//! FastMoji for Windows: a plain Win32 app. One thread runs the message loop, the keyboard hook and
//! every window; only the look at the focused field happens on worker threads. See `README.md`.
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod focus;
#[cfg(windows)]
mod keyboard;
#[cfg(windows)]
mod panel;
#[cfg(windows)]
mod settings_window;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run() {
        win::error_box(&format!("FastMoji cannot start: {e}"));
    }
}

/// Lets the workspace build everywhere; the app itself is Windows-only.
#[cfg(not(windows))]
fn main() {
    eprintln!("This is the Windows port of FastMoji: build it with --target x86_64-pc-windows-gnu.");
    std::process::exit(1);
}
