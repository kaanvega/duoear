//! DuoEar tray application: system tray icon, global hotkeys and an HTML-UI
//! window (tao + wry), opened from the tray, on top of the `duoear` backend. No
//! console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alarm;
mod app;
mod autostart;
mod delays;
mod hotkeys;
mod icon;
mod instance;
mod log;
mod model;
mod report;
mod state;
mod tray;

#[derive(Default)]
pub struct Args {
    /// Open the window at startup; otherwise only the tray icon appears.
    pub show: bool,
    /// Quit through the normal path after this many seconds (smoke tests).
    pub exit_after: Option<u64>,
    /// Write an event log to the settings directory.
    pub log: bool,
    /// Switch the test tick on as soon as the session is running (smoke tests).
    pub tick: bool,
}

fn parse_args() -> Args {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--show" => args.show = true,
            // Starting hidden is the default; existing autostart entries pass this.
            "--minimized" => {}
            "--log" => args.log = true,
            "--tick" => args.tick = true,
            "--exit-after" => args.exit_after = it.next().and_then(|v| v.parse().ok()),
            // Unknown arguments are ignored: there is no console to complain on.
            _ => {}
        }
    }
    args
}

fn main() {
    let args = parse_args();
    if args.log {
        log::enable();
    }
    log::event(&format!(
        "start (show={}, exit_after={:?}, tick={})",
        args.show, args.exit_after, args.tick
    ));

    // A second launch only asks the first one to show its window.
    let Some(instance) = instance::acquire() else {
        log::event("another instance is running: exiting");
        return;
    };

    // The GUI defaults to managing the Windows default output; the console
    // front end keeps its default of off.
    let settings = duoear::settings::load_with(duoear::Settings {
        manage_default_device: true,
        ..duoear::Settings::default()
    });

    settings.language.apply();

    // Runs the event loop until the program quits (the process ends from
    // inside the loop's last event); comes back only if the UI could not start.
    app::run(settings, instance, &args);
    log::event("main returns");
}
