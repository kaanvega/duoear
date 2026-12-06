//! DuoEar tray application: window, system tray icon and global hotkeys on top
//! of the `duoear` backend. No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod hotkeys;
mod icon;
mod instance;
mod log;
mod model;
mod state;
mod tray;

use eframe::egui;
use std::time::Duration;

#[derive(Default)]
struct Args {
    /// Start hidden in the tray (what the autostart entry uses).
    minimized: bool,
    /// Quit through the normal path after this many seconds (smoke tests).
    exit_after: Option<u64>,
    /// Write an event log to the settings directory.
    log: bool,
}

fn parse_args() -> Args {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--minimized" => args.minimized = true,
            "--log" => args.log = true,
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
    log::event(&format!("start (minimized={}, exit_after={:?})", args.minimized, args.exit_after));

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

    let viewport = egui::ViewportBuilder::default()
        .with_title("DuoEar")
        .with_inner_size([380.0, 560.0])
        .with_resizable(false)
        .with_maximize_button(false)
        .with_icon(egui::IconData { rgba: icon::rgba(64, true), width: 64, height: 64 });
    let options = eframe::NativeOptions { viewport, ..Default::default() };

    let instance = &instance;
    let result = eframe::run_native(
        "DuoEar",
        options,
        Box::new(move |cc| {
            app::apply_style(&cc.egui_ctx);
            let shared = state::Shared::new(cc.egui_ctx.clone(), settings);

            // Tray and hotkeys are created here, on the thread that runs the
            // window loop, and handle their events in callbacks (see tray.rs
            // and hotkeys.rs), so they keep working while the window is hidden.
            let enabled = shared.lock().settings.enabled;
            let tray = tray::Tray::create(&shared, enabled);
            let hotkeys = hotkeys::install(&shared);

            let s = shared.clone();
            instance.on_show_request(move || {
                log::event("second launch asked for the window");
                s.show_window();
            });
            if let Some(secs) = args.exit_after {
                let s = shared.clone();
                let _ = std::thread::Builder::new().name("duoear-exit-after".into()).spawn(move || {
                    std::thread::sleep(Duration::from_secs(secs));
                    log::event("--exit-after elapsed");
                    s.quit();
                });
            }

            shared.reconcile();
            Ok(Box::new(app::App::new(shared, tray, hotkeys, args.minimized)))
        }),
    );
    if let Err(e) = result {
        log::event(&format!("eframe error: {e}"));
    }
    log::event("main returns");
}
