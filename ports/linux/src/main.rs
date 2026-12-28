//! FastMoji for Linux: a GTK 3 app that watches and types keys on X11, and falls back to a
//! picker opened by command or tray icon on Wayland. See `README.md` for what works where.

mod app;
mod clipboard;
mod focus;
mod panel;
mod settings_window;
mod tray;
mod x11;

use gtk::gio;
use gtk::prelude::*;
use std::process::ExitCode;

const APP_ID: &str = "dev.coprimal.FastMoji";
const USAGE: &str = "\
FastMoji: insert emoji anywhere

Usage: fastmoji [OPTION]

  (none)        Start FastMoji, or open Settings if it is already running
  --background  Start without opening any window (used at login)
  --pick        Open or close the picker; bind it to a shortcut on Wayland
  --settings    Open Settings
  --pause       Pause for 1 hour
  --resume      End the pause
  --quit        Quit the running FastMoji
  --version     Print the version
  --help        Print this help";

fn main() -> ExitCode {
    let argument = std::env::args().nth(1).unwrap_or_default();
    match argument.as_str() {
        focus::HELPER_FLAG => {
            focus::run_helper();
            return ExitCode::SUCCESS;
        }
        "--version" => {
            println!("FastMoji {}", fastmoji_core::VERSION);
            return ExitCode::SUCCESS;
        }
        "--help" | "-h" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        "" | "--background" | "--pick" | "--settings" | "--pause" | "--resume" | "--quit" => {}
        other => {
            eprintln!("fastmoji: unknown option {other}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    }

    // One instance: a second launch hands its command line to the first.
    let application = gtk::Application::new(Some(APP_ID), gio::ApplicationFlags::HANDLES_COMMAND_LINE);
    application.connect_command_line(|application, command_line| {
        let arguments = command_line.arguments();
        let argument = arguments.get(1).and_then(|a| a.to_str()).unwrap_or_default();
        app::command(application, argument);
        0
    });
    application.connect_shutdown(|_| app::shutdown());
    let status = application.run();
    ExitCode::from(status.value() as u8)
}
