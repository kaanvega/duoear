//! State shared between the window, the tray menu, the global hotkeys and the
//! helper threads. Every user action (from any source) goes through [`Shared`],
//! so the window, the tray and the hotkeys can never disagree.
//!
//! Lock rule: the [`Core`] mutex is only held for short, non-blocking work
//! (never while drawing, never across a Win32 call that pumps messages), because
//! tray and hotkey callbacks run on the UI thread and lock it too.

use crate::log;
use crate::model;
use duoear::{Session, SessionConfig, Settings, Status};
use eframe::egui;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long after the last change settings are written to disk.
const SAVE_DELAY: Duration = Duration::from_millis(1000);

/// A window change asked for by some thread; the UI thread carries it out in
/// `App::logic`, which also runs while the window is hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCmd {
    Show,
    Hide,
    Close,
}

pub struct Core {
    /// The persisted choices; `offset_ms`, `mono` and `vol` are also what the
    /// live controls are set from whenever they change or a session starts.
    pub settings: Settings,
    pub session: Option<Session>,
    /// A session is being started or stopped on a helper thread.
    pub busy: bool,
    pub tick: bool,
    /// Latest `Session::status`, `None` while off.
    pub status: Option<Status>,
    pub window_cmd: Option<WindowCmd>,
    /// Our idea of whether the window is on screen.
    pub window_visible: bool,
    pub quitting: bool,
    dirty_since: Option<Instant>,
    /// Hotkeys that could not be registered, as ready-to-show Turkish text.
    pub hotkey_errors: Vec<String>,
    /// Output device names for the drop-downs; `None` until first listed.
    pub devices: Option<Vec<String>>,
    pub devices_loading: bool,
}

impl Core {
    fn mark_dirty(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    /// Copies the live controls into the running session, if any.
    fn push_to_ctl(&self) {
        if let Some(s) = &self.session {
            let ctl = s.ctl();
            self.settings.apply(&ctl);
            ctl.tick.store(self.tick, Relaxed);
        }
    }
}

pub struct Shared {
    core: Mutex<Core>,
    pub ctx: egui::Context,
}

impl Shared {
    pub fn new(ctx: egui::Context, mut settings: Settings) -> Arc<Self> {
        settings.offset_ms = model::clamp_offset(settings.offset_ms);
        settings.vol = [model::clamp_vol(settings.vol[0]), model::clamp_vol(settings.vol[1])];
        let shared = Arc::new(Shared {
            core: Mutex::new(Core {
                settings,
                session: None,
                busy: false,
                tick: false,
                status: None,
                window_cmd: None,
                window_visible: false,
                quitting: false,
                dirty_since: None,
                hotkey_errors: Vec::new(),
                devices: None,
                devices_loading: false,
            }),
            ctx,
        });
        shared.spawn_saver();
        shared
    }

    pub fn lock(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn repaint(&self) {
        self.ctx.request_repaint();
    }

    /// Writes settings about a second after the last change, from its own
    /// thread so it does not depend on the window loop (which sleeps while hidden).
    fn spawn_saver(self: &Arc<Self>) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("duoear-save".into()).spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            let to_save = {
                let mut c = me.lock();
                if c.quitting {
                    return; // shutdown() does the final save
                }
                match c.dirty_since {
                    Some(t) if t.elapsed() >= SAVE_DELAY => {
                        c.dirty_since = None;
                        Some(c.settings.clone())
                    }
                    _ => None,
                }
            };
            if let Some(s) = to_save {
                s.save();
            }
        });
    }

    // ---- session on/off -------------------------------------------------

    /// Brings reality in line with `settings.enabled`: starts or stops the
    /// session on a helper thread (starting blocks for the first device scan,
    /// stopping for the default-output restore) so the window stays responsive.
    pub fn reconcile(self: &Arc<Self>) {
        let mut c = self.lock();
        if c.busy || c.quitting {
            return;
        }
        if c.settings.enabled && c.session.is_none() {
            c.busy = true;
            let config = SessionConfig::from(&c.settings);
            drop(c);
            let me = self.clone();
            let spawned = std::thread::Builder::new().name("duoear-start".into()).spawn(move || {
                log::event("session starting");
                let session = Session::start(config.clone());
                {
                    let mut c = me.lock();
                    c.session = Some(session);
                    c.busy = false;
                    // Anything changed while the session was starting is applied now.
                    let s = &c.settings;
                    if (&s.src, &s.a, &s.b) != (&config.src, &config.a, &config.b) {
                        if let Some(sess) = &c.session {
                            sess.set_devices(&s.src, &s.a, &s.b);
                        }
                    }
                    c.push_to_ctl();
                }
                log::event("session started");
                me.repaint();
                me.reconcile();
            });
            if spawned.is_err() {
                self.lock().busy = false;
                log::event("could not spawn session start thread");
            }
        } else if !c.settings.enabled && c.session.is_some() {
            c.busy = true;
            c.tick = false;
            let session = c.session.take();
            c.status = None;
            drop(c);
            let me = self.clone();
            // The session moves into the closure; if spawning fails it is dropped
            // right here, which stops it synchronously.
            let spawned = std::thread::Builder::new().name("duoear-stop".into()).spawn(move || {
                log::event("session stopping");
                drop(session);
                me.lock().busy = false;
                log::event("session stopped");
                me.repaint();
                me.reconcile();
            });
            if spawned.is_err() {
                self.lock().busy = false;
            }
        }
    }

    pub fn set_enabled(self: &Arc<Self>, on: bool) {
        {
            let mut c = self.lock();
            if c.quitting || c.settings.enabled == on {
                return;
            }
            c.settings.enabled = on;
            if !on {
                c.tick = false;
            }
            c.mark_dirty();
        }
        log::event(if on { "enable" } else { "disable" });
        self.reconcile();
        self.repaint();
    }

    pub fn toggle_enabled(self: &Arc<Self>) {
        let now = self.lock().settings.enabled;
        self.set_enabled(!now);
    }

    // ---- live controls --------------------------------------------------

    pub fn set_offset(&self, ms: i32) {
        let mut c = self.lock();
        c.settings.offset_ms = model::clamp_offset(ms);
        c.push_to_ctl();
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    pub fn nudge(&self, delta: i32) {
        let now = self.lock().settings.offset_ms;
        self.set_offset(model::step_offset(now, delta));
        log::event(&format!("offset {:+} -> {}", delta, self.lock().settings.offset_ms));
    }

    /// Test tick on/off. Needs a running session; ignored while off.
    pub fn toggle_tick(&self) {
        let mut c = self.lock();
        c.tick = c.session.is_some() && !c.tick;
        c.push_to_ctl();
        let on = c.tick;
        drop(c);
        log::event(if on { "tick on" } else { "tick off" });
        self.repaint();
    }

    pub fn set_mono(&self, mono: bool) {
        let mut c = self.lock();
        c.settings.mono = mono;
        c.push_to_ctl();
        c.mark_dirty();
    }

    pub fn set_vol(&self, idx: usize, percent: i32) {
        let mut c = self.lock();
        c.settings.vol[idx] = model::clamp_vol(percent);
        c.push_to_ctl();
        c.mark_dirty();
    }

    pub fn set_devices(&self, src: String, a: String, b: String) {
        let mut c = self.lock();
        c.settings.src = src;
        c.settings.a = a;
        c.settings.b = b;
        if let Some(s) = &c.session {
            s.set_devices(&c.settings.src, &c.settings.a, &c.settings.b);
        }
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    pub fn set_manage_default(&self, on: bool) {
        let mut c = self.lock();
        c.settings.manage_default_device = on;
        if let Some(s) = &c.session {
            s.set_manage_default_device(on);
        }
        c.mark_dirty();
    }

    /// Refreshes the cached status read-out (called from `App::logic`).
    pub fn refresh_status(&self) {
        let mut c = self.lock();
        c.status = c.session.as_ref().map(|s| s.status());
    }

    /// Lists output devices on a helper thread (COM calls; keeps the UI free).
    pub fn refresh_devices(self: &Arc<Self>) {
        {
            let mut c = self.lock();
            if c.devices_loading {
                return;
            }
            c.devices_loading = true;
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("duoear-devices".into()).spawn(move || {
            let mut names = duoear::list_output_devices();
            names.sort();
            names.dedup();
            let mut c = me.lock();
            c.devices = Some(names);
            c.devices_loading = false;
            drop(c);
            me.repaint();
        });
        if spawned.is_err() {
            self.lock().devices_loading = false;
        }
    }

    // ---- window ---------------------------------------------------------

    fn ask_window(&self, cmd: WindowCmd) {
        self.lock().window_cmd = Some(cmd);
        // Wakes the UI loop; while the window is hidden eframe then runs
        // `App::logic`, which carries the command out.
        self.repaint();
    }

    pub fn show_window(&self) {
        log::event("show window");
        self.ask_window(WindowCmd::Show);
    }

    pub fn hide_window(&self) {
        log::event("hide window");
        self.ask_window(WindowCmd::Hide);
    }

    pub fn toggle_window(&self) {
        let visible = {
            let c = self.lock();
            // A pending command is the newer truth.
            match c.window_cmd {
                Some(WindowCmd::Show) => true,
                Some(WindowCmd::Hide) => false,
                _ => c.window_visible,
            }
        };
        if visible {
            self.hide_window();
        } else {
            self.show_window();
        }
    }

    // ---- quitting -------------------------------------------------------

    /// Quits: stops the session (default output restored), saves settings and
    /// then closes the window, which ends the program through eframe's normal
    /// exit. Runs on a helper thread so a slow audio shutdown cannot freeze the UI.
    pub fn quit(self: &Arc<Self>) {
        {
            let mut c = self.lock();
            if c.quitting {
                return;
            }
            c.quitting = true;
        }
        log::event("quit requested");
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("duoear-quit".into()).spawn(move || {
            me.shutdown();
            me.ask_window(WindowCmd::Close);
            // Safety net: the session is already gone at this point, so leaving
            // through process::exit cannot strand the default output device.
            std::thread::sleep(Duration::from_secs(3));
            log::event("watchdog: window did not close, exiting");
            std::process::exit(0);
        });
        if spawned.is_err() {
            self.shutdown();
            self.ask_window(WindowCmd::Close);
        }
    }

    /// Stops the session (waiting for a start/stop in progress), hands the
    /// default output back and saves settings. Idempotent.
    pub fn shutdown(&self) {
        let session = loop {
            let mut c = self.lock();
            c.quitting = true;
            if !c.busy {
                c.tick = false;
                c.status = None;
                break c.session.take();
            }
            drop(c);
            std::thread::sleep(Duration::from_millis(20));
        };
        if session.is_some() {
            log::event("shutdown: stopping session");
        }
        // Dropping stops the streams and restores the default output device.
        drop(session);
        let settings = self.lock().settings.clone();
        settings.save();
        log::event("shutdown: settings saved");
    }
}
