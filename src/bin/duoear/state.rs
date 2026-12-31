//! State shared between the window, the tray menu, the global hotkeys and the
//! helper threads. Every user action (from any source) goes through [`Shared`],
//! so the window, the tray and the hotkeys can never disagree.
//!
//! Lock rule: the [`Core`] mutex is only held for short, non-blocking work
//! (never while drawing, never across a Win32 call that pumps messages), because
//! tray, hotkey and webview callbacks run on the UI thread and lock it too.

use crate::autostart;
use crate::log;
use crate::model::{self, Role};
use duoear::bluetooth::PairedDevice;
use duoear::{Language, Session, SessionConfig, Settings, Status, Transport};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long after the last change settings are written to disk.
const SAVE_DELAY: Duration = Duration::from_millis(1000);

/// "left" or "right", for log lines about a backend ear index.
fn ear_word(idx: usize) -> &'static str {
    if idx == model::IDX_LEFT {
        "left"
    } else {
        "right"
    }
}

/// Wakes the UI event loop (from any thread) so it looks at the shared state.
pub type Waker = Box<dyn Fn() + Send + Sync>;

/// A window change asked for by some thread; the UI thread carries it out in
/// the app's pump, which every wake runs, also while the window is hidden.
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
    /// Output device names for the tray's device menus; `None` until first listed.
    pub devices: Option<Vec<String>>,
    pub devices_loading: bool,
    /// Bluetooth devices Windows remembers, read together with `devices`.
    pub paired: Vec<PairedDevice>,
    /// How each output is attached, read together with `devices`.
    pub transports: Vec<(String, Transport)>,
    /// The tray's "Kurulum…" asked the page to open its setup screen; the pump
    /// does it as soon as the page is ready.
    pub setup_requested: bool,
    /// Counts the changes the user made to the delay (not profile changes).
    pub offset_edits: u64,
    /// The outcome of a problem report the page has not heard of yet.
    pub reported: Option<bool>,
    /// "Start with Windows" is on. Read from the registry at startup and after
    /// each change, never in the pump.
    pub autostart: bool,
}

impl Core {
    fn mark_dirty(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    /// The devices as `(sink, a, b)`, to tell afterwards whether they changed.
    fn devices_now(&self) -> (String, String, String) {
        (self.settings.src.clone(), self.settings.a.clone(), self.settings.b.clone())
    }

    /// Carries the live values into the running session after a profile change
    /// (a saved list or an activation): the devices when they differ from
    /// `before`, then delay, volumes and channel mode. Marks the settings for saving.
    fn apply_live(&mut self, before: &(String, String, String)) {
        if &self.devices_now() != before {
            if let Some(s) = &self.session {
                s.set_devices(&self.settings.src, &self.settings.a, &self.settings.b);
            }
        }
        self.push_to_ctl();
        self.mark_dirty();
    }

    /// LE Audio plays right now, so its delay is the one in effect.
    fn le_active(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.ctl().le_active.load(Relaxed))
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

struct BusyGuard {
    shared: Arc<Shared>,
    armed: bool,
}

impl BusyGuard {
    fn new(shared: Arc<Shared>) -> Self {
        Self { shared, armed: true }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        if self.armed {
            self.shared.lock().busy = false;
        }
    }
}

struct DevicesLoadingGuard {
    shared: Arc<Shared>,
    armed: bool,
}

impl DevicesLoadingGuard {
    fn new(shared: Arc<Shared>) -> Self {
        Self { shared, armed: true }
    }
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DevicesLoadingGuard {
    fn drop(&mut self) {
        if self.armed {
            self.shared.lock().devices_loading = false;
        }
    }
}

/// Writes settings to where they are kept.
type Write = Box<dyn Fn(&Settings) + Send + Sync>;

pub struct Shared {
    core: Mutex<Core>,
    waker: Waker,
    /// Wakes the saver thread: something may be dirty, or the program quits.
    save_wake: Condvar,
    /// Held while writing, so an older copy of the settings cannot land after a
    /// newer one.
    write: Mutex<Write>,
}

impl Shared {
    pub fn new(waker: Waker, settings: Settings) -> Arc<Self> {
        Self::with_writer(waker, settings, Box::new(Settings::save))
    }

    fn with_writer(waker: Waker, mut settings: Settings, write: Write) -> Arc<Self> {
        settings.offset_ms = model::clamp_offset(settings.offset_ms);
        settings.offset_le_ms = settings.offset_le_ms.map(model::clamp_offset);
        for p in &mut settings.profiles {
            p.offset_ms = model::clamp_offset(p.offset_ms);
            p.offset_le_ms = p.offset_le_ms.map(model::clamp_offset);
            p.vol_left = model::clamp_vol(p.vol_left);
            p.vol_right = model::clamp_vol(p.vol_right);
        }
        settings.copy_active_to_live();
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
                devices: None,
                devices_loading: false,
                paired: Vec::new(),
                transports: Vec::new(),
                setup_requested: false,
                offset_edits: 0,
                reported: None,
                autostart: false,
            }),
            waker,
            save_wake: Condvar::new(),
            write: Mutex::new(write),
        });
        shared.spawn_saver();
        shared
    }

    pub fn lock(&self) -> MutexGuard<'_, Core> {
        self.core.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Asks the UI loop to run its pump (state push, tray sync, window commands).
    /// Every change of the settings ends here, so the saver is woken too.
    fn repaint(&self) {
        self.save_wake.notify_all();
        (self.waker)();
    }

    /// Writes the settings as they are now. The copy is taken while holding the
    /// writer, so writes happen in the order of the copies.
    fn save_now(&self) {
        let write = self.write.lock().unwrap_or_else(|e| e.into_inner());
        let settings = self.lock().settings.clone();
        write(&settings);
    }

    /// Writes settings about a second after the last change, from its own
    /// thread so it does not depend on the UI loop (which sleeps while hidden).
    fn spawn_saver(self: &Arc<Self>) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("duoear-save".into()).spawn(move || loop {
            {
                let mut c = me.lock();
                loop {
                    if c.quitting {
                        return; // shutdown() does the final save
                    }
                    let left = c.dirty_since.map(|t| SAVE_DELAY.saturating_sub(t.elapsed()));
                    c = match left {
                        None => me.save_wake.wait(c).unwrap_or_else(|e| e.into_inner()),
                        Some(left) if !left.is_zero() => {
                            me.save_wake.wait_timeout(c, left).unwrap_or_else(|e| e.into_inner()).0
                        }
                        Some(_) => break,
                    };
                }
                c.dirty_since = None;
            }
            me.save_now();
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
                let mut busy_guard = BusyGuard::new(me.clone());
                log::event("session starting");
                let session = Session::start(config.clone());
                {
                    let mut c = me.lock();
                    c.session = Some(session);
                    c.busy = false;
                    busy_guard.disarm();
                    // Anything changed while the session was starting is applied now.
                    let s = &c.settings;
                    if let Some(sess) = &c.session {
                        if (&s.src, &s.a, &s.b) != (&config.src, &config.a, &config.b) {
                            sess.set_devices(&s.src, &s.a, &s.b);
                        }
                        if s.manage_default_device != config.manage_default_device {
                            sess.set_manage_default_device(s.manage_default_device);
                        }
                        if s.le_low_latency != config.le_low_latency {
                            sess.set_le_low_latency(s.le_low_latency);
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
                let mut busy_guard = BusyGuard::new(me.clone());
                log::event("session stopping");
                drop(session);
                {
                    me.lock().busy = false;
                    busy_guard.disarm();
                }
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

    /// Sets the delay in effect (LE Audio has its own). Returns false (and changes nothing) while the delay is
    /// locked, whatever asked: UI, hotkeys or the tray.
    pub fn set_offset(&self, ms: i32) -> bool {
        let mut c = self.lock();
        if c.settings.locked {
            drop(c);
            log::event(&format!("offset change to {ms} refused: delay is locked"));
            return false;
        }
        let le = c.le_active();
        let ms = model::clamp_offset(ms);
        if ms != c.settings.effective_offset(le) {
            c.offset_edits += 1;
        }
        c.settings.set_offset(ms, le);
        c.push_to_ctl();
        c.mark_dirty();
        drop(c);
        self.repaint();
        true
    }

    pub fn nudge(&self, delta: i32) {
        let now = {
            let c = self.lock();
            c.settings.effective_offset(c.le_active())
        };
        let next = model::step_offset(now, delta);
        if self.set_offset(next) {
            log::event(&format!("offset {delta:+} -> {next}"));
        }
    }

    /// Locks or unlocks the delay (persisted).
    pub fn set_locked(&self, on: bool) {
        let mut c = self.lock();
        if c.settings.locked == on {
            return;
        }
        c.settings.locked = on;
        c.mark_dirty();
        drop(c);
        log::event(if on { "delay locked" } else { "delay unlocked" });
        self.repaint();
    }

    /// Test tick on/off. Needs a running session; ignored while off.
    pub fn set_tick(&self, on: bool) {
        let mut c = self.lock();
        c.tick = c.session.is_some() && on;
        c.push_to_ctl();
        let on = c.tick;
        drop(c);
        log::event(if on { "tick on" } else { "tick off" });
        self.repaint();
    }

    pub fn toggle_tick(&self) {
        let now = self.lock().tick;
        self.set_tick(!now);
    }

    pub fn set_mono(&self, mono: bool) {
        let mut c = self.lock();
        c.settings.mono = mono;
        c.settings.sync_active_calibration();
        c.push_to_ctl();
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    pub fn set_vol(&self, idx: usize, percent: i32) {
        let mut c = self.lock();
        c.settings.vol[idx] = model::clamp_vol(percent);
        c.settings.sync_active_calibration();
        c.push_to_ctl();
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    /// Level of the source audio for the UI meter, 0..=1, or `None` while no
    /// session runs. Takes (and resets) the peak seen since the last call and
    /// applies the sink's mute state, so a muted sink reads as silence.
    pub fn level(&self) -> Option<f32> {
        let ctl = self.lock().session.as_ref()?.ctl();
        let peak = ctl.src_peak.swap(0, Relaxed) as f32;
        let gain = ctl.sink_gain.load(Relaxed) as f32;
        Some((peak * gain / 1_000_000.0).clamp(0.0, 1.0))
    }

    pub fn set_devices(&self, src: String, a: String, b: String) {
        let mut c = self.lock();
        c.settings.src = src;
        c.settings.a = a;
        c.settings.b = b;
        c.settings.sync_active_devices();
        if let Some(s) = &c.session {
            s.set_devices(&c.settings.src, &c.settings.a, &c.settings.b);
        }
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    /// Uses `name` (a full device name, or "" for none) for one role and keeps
    /// the other two as they are. For an ear, the other ear takes over this
    /// ear's device when `name` was its device (a swap), and the sink's device
    /// is refused. The active profile follows (see [`Shared::set_devices`]).
    pub fn choose_device(&self, role: Role, name: String) {
        let (src, a, b) = {
            let c = self.lock();
            (c.settings.src.clone(), c.settings.a.clone(), c.settings.b.clone())
        };
        let idx = match role {
            // Recording an ear's own output would feed it back into itself.
            Role::Sink if model::same_device(&name, &a) || model::same_device(&name, &b) => {
                log::event(&format!("devices: {name:?} as the source refused: an ear uses it"));
                self.repaint();
                return;
            }
            Role::Sink => {
                log::event(&format!("devices: sink={name:?} right={a:?} left={b:?}"));
                self.set_devices(name, a, b);
                return;
            }
            Role::Right => model::IDX_RIGHT,
            Role::Left => model::IDX_LEFT,
        };
        match model::assign_ear(&a, &b, &src, idx, &name) {
            Some((new_a, new_b)) => {
                log::event(&format!("devices: {} ear -> {name:?}: right={new_a:?} left={new_b:?}", ear_word(idx)));
                self.set_devices(src, new_a, new_b);
            }
            None => {
                if duoear::session::name_matches(&name, &src) {
                    log::event(&format!("devices: {name:?} for {} ear refused: it is the audio source", ear_word(idx)));
                } else {
                    log::event(&format!("devices: {name:?} is already in the {} ear", ear_word(idx)));
                }
                // A tray menu click has flipped its check item: set it right.
                self.repaint();
            }
        }
    }

    // ---- profiles -------------------------------------------------------

    /// Makes the profile `id` the active one: its devices, delay, volumes and
    /// channel mode become the live values and reach the running session. The
    /// delay lock only guards manual changes, so it does not stop this.
    pub fn activate_profile(&self, id: &str) {
        let mut c = self.lock();
        if c.quitting {
            return;
        }
        let before = c.devices_now();
        if !c.settings.activate(id) {
            drop(c);
            log::event(&format!("profile {id:?} activation refused: no such profile"));
            return;
        }
        c.apply_live(&before);
        drop(c);
        log::event(&format!("profile {id:?} activated"));
        self.repaint();
    }

    /// Carries out a `profile:save` message (`None`: it was invalid). An invalid
    /// message, or one that puts the audio source in an ear, changes nothing.
    pub fn save_profiles(&self, save: Option<model::ProfileSave>) {
        let mut c = self.lock();
        if c.quitting {
            return;
        }
        let outcome = save.and_then(|s| model::apply_profile_save(&c.settings.profiles, &c.settings.src, &s));
        let Some((profiles, active)) = outcome else {
            drop(c);
            log::event("profile save refused: invalid message");
            return;
        };
        let before = c.devices_now();
        let count = profiles.len();
        c.settings.profiles = profiles;
        c.settings.activate(&active);
        // First setup never asks for the source when a quiet output is free.
        let source = c.devices.as_deref().and_then(|d| model::source_after_save(&c.settings, d, &c.transports, &c.paired));
        if let Some(name) = &source {
            c.settings.src = name.clone();
        }
        c.apply_live(&before);
        drop(c);
        log::event(&format!("profiles saved: {count}, active {active:?}"));
        if let Some(name) = source {
            log::event(&format!("devices: source chosen: {name:?}"));
        }
        self.repaint();
    }

    /// A problem report was copied (or not): the pump tells the page.
    pub fn report_done(&self, copied: bool) {
        self.lock().reported = Some(copied);
        self.repaint();
    }

    /// Shows the window and has the page open its setup screen.
    pub fn open_setup(&self) {
        self.lock().setup_requested = true;
        self.show_window();
    }

    pub fn set_manage_default(&self, on: bool) {
        let mut c = self.lock();
        c.settings.manage_default_device = on;
        if let Some(s) = &c.session {
            s.set_manage_default_device(on);
        }
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    pub fn set_le_low_latency(&self, on: bool) {
        let mut c = self.lock();
        c.settings.le_low_latency = on;
        if let Some(s) = &c.session {
            s.set_le_low_latency(on);
        }
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    pub fn set_lip_sync_bridge(&self, on: bool) {
        let mut c = self.lock();
        c.settings.lip_sync_bridge = on;
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    pub fn set_tray_live(&self, on: bool) {
        let mut c = self.lock();
        c.settings.tray_live = on;
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    /// Changes the language of everything; the pump then relabels the tray menu
    /// and tells the page.
    pub fn set_language(&self, language: Language) {
        language.apply();
        let mut c = self.lock();
        c.settings.language = language;
        c.mark_dirty();
        drop(c);
        log::event(&format!("language: {}", language.code()));
        self.repaint();
    }

    pub fn set_tray_notes(&self, on: bool) {
        let mut c = self.lock();
        c.settings.tray_notes = on;
        c.mark_dirty();
        drop(c);
        self.repaint();
    }

    /// Reads the autostart entry (a registry read) into the shared state.
    pub fn reload_autostart(&self) {
        let on = autostart::is_enabled();
        self.lock().autostart = on;
    }

    /// Turns "Start with Windows" on or off. A failure is only logged (there is
    /// nowhere to show it); either way the state is re-read so the menu check
    /// shows what the registry really holds.
    pub fn set_autostart(&self, on: bool) {
        if !autostart::SUPPORTED {
            return;
        }
        // No lock is held during the registry write.
        match autostart::set_enabled(on) {
            Ok(()) => log::event(&format!("autostart set to {on}")),
            Err(e) => log::event(&format!("autostart: could not set {on}: {e}")),
        }
        self.reload_autostart();
        self.repaint();
    }

    /// Refreshes the cached status read-out (called from the app's pump).
    pub fn refresh_status(&self) {
        let mut c = self.lock();
        c.status = c.session.as_ref().map(|s| s.status());
    }

    /// Lists output devices and the Bluetooth link states on a helper thread
    /// (COM calls; keeps the UI free).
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
            let mut loading_guard = DevicesLoadingGuard::new(me.clone());
            let mut names = duoear::list_output_devices();
            names.sort();
            names.dedup();
            // The Bluetooth lookups take a few ms, so they are done here too.
            let paired = duoear::bluetooth::paired_devices();
            let transports = duoear::transport::render_transports();
            let mut c = me.lock();
            c.devices = Some(names);
            c.paired = paired;
            c.transports = transports;
            c.devices_loading = false;
            loading_guard.disarm();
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
        // Wakes the UI loop, whose pump carries the command out (also while
        // the window is hidden).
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
    /// then closes the window, which ends the event loop and with it the
    /// program. Runs on a helper thread so a slow audio shutdown cannot freeze the UI.
    pub fn quit(self: &Arc<Self>) {
        {
            let mut c = self.lock();
            if c.quitting {
                return;
            }
            c.quitting = true;
        }
        self.save_wake.notify_all();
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
        self.save_wake.notify_all();
        self.save_now();
        log::event("shutdown: settings saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// Shared state whose settings "file" is a list of the delays written.
    fn shared_with(write: impl Fn(i32) + Send + Sync + 'static) -> Arc<Shared> {
        Shared::with_writer(Box::new(|| {}), Settings::default(), Box::new(move |s| write(s.offset_ms)))
    }

    #[test]
    fn a_device_choice_that_changes_nothing_still_wakes_the_menu() {
        let (tx, woken) = mpsc::channel();
        let tx = Mutex::new(tx);
        let waker = Box::new(move || {
            let _ = tx.lock().unwrap().send(());
        });
        let settings = Settings { src: "Sink".into(), a: "Wired".into(), b: "Aid".into(), ..Settings::default() };
        let shared = Shared::with_writer(waker, settings, Box::new(|_| {}));
        for (role, name) in [(Role::Right, "Wired"), (Role::Right, "Sink"), (Role::Sink, "Wired")] {
            shared.choose_device(role, name.into());
            assert!(woken.try_recv().is_ok(), "{role:?} {name}");
        }
        assert_eq!(shared.lock().settings.a, "Wired");
        shared.shutdown();
    }

    #[test]
    fn saving_profiles_chooses_a_quiet_source_when_none_is_there() {
        let settings = Settings { src: String::new(), ..Settings::default() };
        let shared = Shared::with_writer(Box::new(|| {}), settings, Box::new(|_| {}));
        let save = r#"{"profiles":[{"id":null,"name":"x","left":"Aid","right":"Wired"}],"active":0}"#;
        // Without a device list nothing is picked.
        shared.save_profiles(model::parse_profile_save(save));
        assert_eq!(shared.lock().settings.src, "");
        shared.lock().devices = Some(vec!["Aid".into(), "Realtek Digital Output".into(), "Wired".into()]);
        shared.save_profiles(model::parse_profile_save(save));
        assert_eq!(shared.lock().settings.src, "Realtek Digital Output");
        shared.shutdown();
    }

    #[test]
    fn only_a_real_change_of_the_delay_counts_as_an_edit() {
        let shared = shared_with(|_| {});
        shared.set_offset(10);
        shared.set_offset(10);
        shared.set_offset(9999);
        shared.set_offset(9999);
        assert_eq!(shared.lock().offset_edits, 2);
        shared.set_locked(true);
        shared.set_offset(20);
        assert_eq!(shared.lock().offset_edits, 2);
        shared.shutdown();
    }

    #[test]
    fn a_change_is_saved_on_its_own_after_a_while() {
        let (tx, rx) = mpsc::channel();
        let shared = shared_with(move |ms| {
            let _ = tx.send((ms, Instant::now()));
        });
        let changed = Instant::now();
        shared.set_offset(10);
        shared.set_offset(20);
        let (ms, at) = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(ms, 20);
        assert!(at - changed >= SAVE_DELAY);
        assert!(rx.recv_timeout(Duration::from_millis(1500)).is_err(), "once");
        shared.shutdown();
    }

    #[test]
    fn a_save_under_way_cannot_land_after_the_final_one() {
        let written = Arc::new(Mutex::new(Vec::new()));
        let (entered_tx, entered) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let (list, released) = (written.clone(), Mutex::new(released));
        let shared = shared_with(move |ms| {
            if ms == 10 {
                let _ = entered_tx.send(());
                let _ = released.lock().unwrap().recv_timeout(Duration::from_secs(10));
            }
            list.lock().unwrap().push(ms);
        });
        shared.set_offset(10);
        entered.recv_timeout(Duration::from_secs(10)).unwrap();
        // The saver is in the middle of writing the old delay.
        shared.set_offset(20);
        let quitting = shared.clone();
        let quit = std::thread::spawn(move || quitting.shutdown());
        std::thread::sleep(Duration::from_millis(200));
        release.send(()).unwrap();
        quit.join().unwrap();
        assert_eq!(*written.lock().unwrap(), [10, 20]);
    }
}
