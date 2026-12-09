//! Legacy Document Converter - WPD, WPS, 123 - Convert old WordPerfect, Works, Lotus 1-2-3 and Quattro Pro files to formats that open today.
//!
//!   legacy_doc_converter.exe                 open the app
//!   legacy_doc_converter.exe --auto-update   internal: background update check/download
//!   legacy_doc_converter.exe --shots <dir>   write screenshots of made-up scenes, then exit
//!                                 (add --theme dark for the dark look)

#![windows_subsystem = "windows"]

mod app;
mod biff;
mod convert;
mod engine;
mod events;
mod license;
mod model;
mod preview;
mod rate;
mod scenes;
mod write;
mod feedback;
mod i18n;
mod settings;
mod shots;
mod theme;
mod update;

fn main() {
    // First thing, always: Velopack may need to run an install/uninstall/
    // update hook and exit before any of our own argument handling runs.
    update::run_app_hooks();

    let args: Vec<String> = std::env::args().skip(1).collect();

    // The detached child spawned below; must not spawn another.
    if args.first().map(String::as_str) == Some("--auto-update") {
        update::run_background_update();
        return;
    }
    if !args.iter().any(|a| a == "--shots") {
        update::maybe_spawn_background_update();
    }

    if let Err(e) = app::run(args) {
        eprintln!("{e}");
    }
}
