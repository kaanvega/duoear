//! The window: a frameless transparent tao window hosting the HTML UI
//! (`ui/index.html`) in a wry webview, and the one event loop that keeps window,
//! webview, tray and shared state in step.
//!
//! The program lives in the tray: the window starts hidden, never has a taskbar
//! button and stays on top, and every opening puts it next to the tray. The
//! webview is only built when the window is first shown, so a tray-only run
//! starts no WebView2 processes, and it is dropped again once the window has
//! been hidden for a while (see [`model::release_at`]); the next opening or card
//! builds it anew. The page animates its way out of the tray icon
//! and back into it; the window goes when the page says it is done.
//!
//! The same window doubles as the card: when something changes while it is
//! closed, it appears small by the tray, without taking the focus, for as long
//! as the page wants (see [`Shown`]).
//!
//! UI -> host messages (`window.ipc.postMessage`) arrive on the UI thread and
//! are handled right in the webview's IPC callback (see [`handle_ipc`]); that
//! callback never blocks. Everything else happens in [`App::pump`], which runs
//! on every wake (any thread can wake the loop through [`Shared`]) and every
//! [`STATUS_EVERY`] while the window is shown or a session runs; the timer
//! wake-ups in between only push the level and move the icon. Otherwise the loop
//! just waits: whatever matters then (tray, hotkeys, second launch) arrives as a
//! wake.

use crate::alarm::Alarm;
use crate::autostart;
use crate::delays::{self, DelayLog};
use crate::hotkeys::{self, Hotkeys};
use crate::icon;
use crate::instance::Guard;
use crate::log;
use crate::model::{self, CheckStep, Command, PickerDevice, Role};
use crate::report;
use crate::state::{Shared, WindowCmd};
use crate::tray::{Tray, TrayView};
use crate::Args;
use duoear::bluetooth::PairedDevice;
use duoear::bridge::{BridgeServer, BridgeSnapshot};
use duoear::{Settings, Status, Transport};
use std::sync::atomic::Ordering::Relaxed;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder};

#[cfg(windows)]
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
#[cfg(windows)]
use wry::{MemoryUsageLevel, WebViewBuilderExtWindows, WebViewExtWindows};

/// The finished UI, embedded in the exe.
const HTML: &str = include_str!("../../../ui/index.html");

/// Level push interval while the window is shown and a session runs.
const LEVEL_EVERY: Duration = Duration::from_millis(16);
/// Longest a status refresh is put off (hot-plug changes show up within this).
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// How often the device list and the Bluetooth links are looked at while the
/// page wants the list (the Bluetooth query takes a few ms).
const DEVICE_POLL: Duration = Duration::from_secs(1);
/// Gap between the opened window and the edges of the work area, logical px.
const TRAY_MARGIN: f64 = 12.0;
/// The window's inner size, open and as the card by the tray, logical px.
const FULL: LogicalSize<f64> = LogicalSize::new(420.0, 716.0);
const CARD: LogicalSize<f64> = LogicalSize::new(344.0, 112.0);
/// The page reports the end of its closing animation; this long is waited at most.
const LEAVE_LIMIT: Duration = Duration::from_millis(600);
/// A card that never reports back is taken down after this long.
const CARD_LIMIT: Duration = Duration::from_secs(20);
/// While the card checks the tick it may stay this long.
const CHECK_LIMIT: Duration = Duration::from_secs(180);
/// The least time between two log lines about dropouts.
const DROPOUT_LOG: Duration = Duration::from_secs(10);
/// How often the tray icon follows the sound, and how often the rest is looked
/// at, while the window is closed and a session runs.
const ICON_EVERY: Duration = Duration::from_millis(66);
const HIDDEN_POLL: Duration = Duration::from_millis(250);

/// What the window is right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Hidden,
    Open,
    /// The page plays its closing animation; the window goes at this time at the latest.
    Leaving(Instant),
    /// The small card by the tray, taken down at this time at the latest.
    Card(Instant),
}

/// Events sent into the event loop from other threads and from the IPC callback.
#[derive(Debug, Clone, Copy)]
enum UserEvent {
    /// Something in the shared state changed: run the pump.
    Wake,
    /// A deadline of [`App::deadline`] was reached.
    Tick,
    /// The page sent `ready`.
    UiReady,
    /// The page sent `busy`: it holds unsaved edits, or no longer does.
    Busy(bool),
    /// The page sent `devices`: it wants the list of output devices.
    DevicesRequested,
    /// The page sent `devices:off`: it does not want the list any more.
    DevicesNotWanted,
    /// Answer the page with a state push even if nothing changed (after a
    /// `profile:save`, which can be refused).
    PushState,
    /// The page's close button.
    CloseButton,
    /// The page's closing animation is over.
    Gone,
    /// The card is over, or was clicked.
    NoteDone,
    NoteOpen,
    NoteCheck(CheckStep),
    /// The page asked for a problem report.
    Report,
}

/// Builds the (hidden) window, then runs the event loop until the program
/// quits. Returns only when the window could not be created (settings are saved
/// and the session is stopped by then).
pub fn run(settings: Settings, instance: Guard, args: &Args) {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let wake_proxy = proxy.clone();
    let shared = Shared::new(
        Box::new(move || {
            let _ = wake_proxy.send_event(UserEvent::Wake);
        }),
        settings,
    );

    let window_builder = WindowBuilder::new()
        .with_title("DuoEar")
        .with_inner_size(FULL)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_visible(false)
        .with_window_icon(Icon::from_rgba(icon::rgba(64, icon::Face::still(true)), 64, 64).ok());
    // The DWM shadow of an undecorated window would be drawn around the whole
    // (transparent) window instead of around the UI panel.
    #[cfg(windows)]
    let window_builder = window_builder.with_undecorated_shadow(false).with_skip_taskbar(true);
    // Skipping the taskbar only removes the button the window has at that
    // moment, and showing it again brings one back. A window owned by a hidden
    // one never gets a button.
    #[cfg(windows)]
    let owner = WindowBuilder::new().with_visible(false).build(&event_loop);
    #[cfg(windows)]
    let window_builder = match &owner {
        Ok(o) => window_builder.with_owner_window(o.hwnd()),
        Err(e) => {
            log::event(&format!("owner window could not be created: {e}"));
            window_builder
        }
    };
    let window = match window_builder.build(&event_loop) {
        Ok(w) => Rc::new(w),
        Err(e) => {
            log::event(&format!("window could not be created: {e}"));
            shared.shutdown();
            return;
        }
    };

    let alarm_proxy = proxy.clone();
    let alarm = Alarm::new(move || {
        let _ = alarm_proxy.send_event(UserEvent::Tick);
    });

    let data_dir = webview_data_dir();
    if let Some(dir) = &data_dir {
        let _ = std::fs::create_dir_all(dir);
    }

    let delays_proxy = proxy.clone();
    let delay_log = DelayLog::open(duoear::settings::data_dir().map(|d| d.join("delays.csv")), move || {
        let _ = delays_proxy.send_event(UserEvent::Wake);
    });

    let mut app = App {
        shared,
        window,
        alarm,
        webview: None,
        hidden_since: None,
        page_busy: false,
        page_again: false,
        web_context: WebContext::new(data_dir),
        proxy,
        #[cfg(windows)]
        _owner: owner.ok(),
        instance,
        tray: None,
        hotkeys: None,
        bridge: None,
        bridge_failed: false,
        exit_after: args.exit_after,
        start_tick: args.tick,
        show_at_start: args.show,
        ui_ready: false,
        force_push: false,
        last_state: None,
        devices_wanted: false,
        force_devices: false,
        next_device_poll: Instant::now(),
        picker_from: None,
        last_picker: None,
        shown: Shown::Hidden,
        enter_owed: false,
        note_owed: None,
        glance: None,
        checking: false,
        asked_ear: model::IDX_LEFT,
        delay_log,
        tracker: delays::Tracker::default(),
        logged_devices: Default::default(),
        logged_dropouts: (0, None),
        meter: icon::Meter::default(),
        face: icon::Face::still(false),
        live: false,
        next_icon: Instant::now(),
        last_icon: Instant::now(),
        visible: false,
        running: false,
        level_active: false,
        exiting: false,
        last_status: Instant::now(),
        next_level: Instant::now(),
        script_errors: 0,
        level_pushes: 0,
        level_max: 0.0,
    };
    event_loop.run(move |event, _, control_flow| app.handle(event, control_flow));
}

/// WebView2 user data folder: `%LOCALAPPDATA%\duoear\webview` on Windows, else
/// next to the settings.
fn webview_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(local).join("duoear").join("webview"));
    }
    duoear::settings::data_dir().map(|d| d.join("webview"))
}

/// The work area (the screen without the taskbar) of the monitor that holds
/// `at`, or of the primary monitor, in physical px.
#[cfg(windows)]
fn work_area(at: Option<(i32, i32)>) -> Option<model::Area> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    };
    let (point, flags) = match at {
        Some((x, y)) => (POINT { x, y }, MONITOR_DEFAULTTONEAREST),
        None => (POINT::default(), MONITOR_DEFAULTTOPRIMARY),
    };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let found = unsafe { GetMonitorInfoW(MonitorFromPoint(point, flags), &mut info) }.as_bool();
    let r = info.rcWork;
    found.then_some(model::Area { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

#[cfg(not(windows))]
fn work_area(_at: Option<(i32, i32)>) -> Option<model::Area> {
    None
}

/// Tells the user why there is no window (there is no console to print to).
fn webview_missing_message() {
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        unsafe {
            MessageBoxW(
                HWND::default(),
                duoear::t!(
                    w!("DuoEar'ın çalışması için Microsoft Edge WebView2 Runtime gerekiyor. Lütfen yükleyip DuoEar'ı yeniden başlatın."),
                    w!("DuoEar needs the Microsoft Edge WebView2 Runtime. Please install it and start DuoEar again.")
                ),
                w!("DuoEar"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

/// One message from the page. Runs on the UI thread inside the webview's
/// callback, so it only flips state and wakes the loop; it never waits.
fn handle_ipc(msg: &str, window: &Window, shared: &Arc<Shared>, proxy: &EventLoopProxy<UserEvent>) {
    let Some(cmd) = model::parse_command(msg) else {
        log::event(&format!("ui: ignored message {:?}", msg.chars().take(60).collect::<String>()));
        return;
    };
    match cmd {
        Command::Ready => {
            let _ = proxy.send_event(UserEvent::UiReady);
        }
        Command::Busy(on) => {
            let _ = proxy.send_event(UserEvent::Busy(on));
        }
        Command::Devices(true) => {
            let _ = proxy.send_event(UserEvent::DevicesRequested);
        }
        Command::Devices(false) => {
            let _ = proxy.send_event(UserEvent::DevicesNotWanted);
        }
        Command::ProfileSave(save) => {
            shared.save_profiles(save);
            let _ = proxy.send_event(UserEvent::PushState);
        }
        Command::Offset(ms) => {
            shared.set_offset(ms);
        }
        Command::Vol { idx, percent } => shared.set_vol(idx, percent),
        Command::Stereo(on) => shared.set_mono(!on),
        Command::Power(on) => shared.set_enabled(on),
        Command::Tick(on) => shared.set_tick(on),
        Command::Lock(on) => shared.set_locked(on),
        Command::Autostart(on) => shared.set_autostart(on),
        Command::ManageDefault(on) => shared.set_manage_default(on),
        Command::LeLowLatency(on) => shared.set_le_low_latency(on),
        Command::LipSyncBridge(on) => shared.set_lip_sync_bridge(on),
        Command::TrayLive(on) => shared.set_tray_live(on),
        Command::TrayNotes(on) => shared.set_tray_notes(on),
        Command::Language(language) => shared.set_language(language),
        Command::Source(name) => shared.choose_device(Role::Sink, name),
        Command::WinDrag => {
            let _ = window.drag_window();
        }
        Command::WinClose => {
            let _ = proxy.send_event(UserEvent::CloseButton);
        }
        Command::WinGone => {
            let _ = proxy.send_event(UserEvent::Gone);
        }
        Command::NoteDone => {
            let _ = proxy.send_event(UserEvent::NoteDone);
        }
        Command::NoteOpen => {
            let _ = proxy.send_event(UserEvent::NoteOpen);
        }
        Command::NoteCheck(step) => {
            let _ = proxy.send_event(UserEvent::NoteCheck(step));
        }
        Command::Report => {
            let _ = proxy.send_event(UserEvent::Report);
        }
        Command::ReportOpen => report::open_issues(),
    }
}

struct App {
    shared: Arc<Shared>,
    window: Rc<Window>,
    /// The loop's timer; `None` where `ControlFlow::WaitUntil` has to do.
    alarm: Option<Alarm>,
    /// `None` until the window is first shown. Declared before `web_context`,
    /// which must outlive it.
    webview: Option<WebView>,
    /// When the window was last taken off the screen.
    hidden_since: Option<Instant>,
    /// The page holds unsaved edits, so its webview must stay.
    page_busy: bool,
    /// A page was shown before this one, so the next skips the start-up animation.
    page_again: bool,
    web_context: WebContext,
    /// For the webview's IPC callback.
    proxy: EventLoopProxy<UserEvent>,
    /// The hidden window that owns `window`, which keeps it off the taskbar.
    #[cfg(windows)]
    _owner: Option<Window>,
    /// Keeps the single-instance lock; also hands us second-launch requests.
    instance: Guard,
    /// Created at `StartCause::Init`, on this thread.
    tray: Option<Tray>,
    hotkeys: Option<Hotkeys>,
    bridge: Option<BridgeServer>,
    bridge_failed: bool,
    exit_after: Option<u64>,
    /// `--tick`: switch the test tick on as soon as the session runs.
    start_tick: bool,
    /// `--show`: open the window right away.
    show_at_start: bool,
    /// The page sent `ready`; nothing is pushed before.
    ui_ready: bool,
    /// Push the state even if it did not change (after `ready`).
    force_push: bool,
    /// The state JSON last pushed to the page.
    last_state: Option<String>,
    /// The page asked for the device list; it is kept up to date from then on.
    devices_wanted: bool,
    /// Push the device list even if it did not change (after a `devices` request).
    force_devices: bool,
    /// When the device list and the Bluetooth links are looked at next.
    next_device_poll: Instant,
    /// What the last device list was built from: the listed devices, the
    /// Bluetooth links, the transports and the sink needle. The list is only
    /// rebuilt when these change.
    picker_from: Option<(Vec<String>, Vec<PairedDevice>, Vec<(String, Transport)>, String)>,
    /// The device list last pushed to the page.
    last_picker: Option<Vec<PickerDevice>>,
    shown: Shown,
    /// The page still has to be told to play its opening animation.
    enter_owed: bool,
    /// A card waiting for the page to be ready.
    note_owed: Option<String>,
    /// The last look at what the card watches.
    glance: Option<model::Glance>,
    /// The card is checking the tick: the tick is on for it.
    checking: bool,
    /// Backend index of the ear the last asking card was about.
    asked_ear: usize,
    delay_log: DelayLog,
    tracker: delays::Tracker,
    /// What the log last said about source, left and right.
    logged_devices: [String; 3],
    /// The dropout count last logged, and when.
    logged_dropouts: (u32, Option<Instant>),
    /// The tray icon: how loud, what it shows, whether it follows the sound.
    meter: icon::Meter,
    face: icon::Face,
    live: bool,
    next_icon: Instant,
    last_icon: Instant,
    /// Window open and not minimised (what `Core::window_visible` mirrors).
    visible: bool,
    /// A session exists (as of the last pump).
    running: bool,
    /// The last level push was a real level, so a final zero is still owed.
    level_active: bool,
    exiting: bool,
    last_status: Instant,
    next_level: Instant,
    script_errors: u32,
    level_pushes: u64,
    level_max: f32,
}

impl App {
    fn handle(&mut self, event: Event<UserEvent>, control_flow: &mut ControlFlow) {
        match event {
            Event::NewEvents(StartCause::Init) => {
                self.init();
                self.pump();
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) | Event::UserEvent(UserEvent::Tick) => self.timer(),
            Event::UserEvent(UserEvent::Wake) => self.pump(),
            Event::UserEvent(UserEvent::UiReady) => {
                log::event("ui ready");
                self.ui_ready = true;
                self.force_push = true;
                self.pump();
            }
            Event::UserEvent(UserEvent::Busy(on)) => self.page_busy = on,
            Event::UserEvent(UserEvent::DevicesRequested) => {
                self.devices_wanted = true;
                self.force_devices = true;
                self.shared.refresh_devices();
                self.next_device_poll = Instant::now() + DEVICE_POLL;
                self.pump();
            }
            Event::UserEvent(UserEvent::DevicesNotWanted) => self.devices_wanted = false,
            Event::UserEvent(UserEvent::PushState) => {
                self.force_push = true;
                self.pump();
            }
            Event::UserEvent(UserEvent::CloseButton)
            | Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                self.close_to_tray();
                self.pump();
            }
            Event::UserEvent(UserEvent::Gone) => {
                if matches!(self.shown, Shown::Leaving(_)) {
                    self.hide();
                    self.pump();
                }
            }
            Event::UserEvent(UserEvent::NoteDone) => {
                if matches!(self.shown, Shown::Card(_)) {
                    self.hide();
                    self.pump();
                }
            }
            Event::UserEvent(UserEvent::NoteOpen) => {
                self.show();
                self.pump();
            }
            Event::UserEvent(UserEvent::NoteCheck(step)) => {
                self.note_check(step);
                self.pump();
            }
            Event::UserEvent(UserEvent::Report) => report::start(&self.shared, self.delay_log.recent()),
            Event::WindowEvent { event: WindowEvent::Focused(true), .. } => {
                // So the arrow keys reach the page.
                self.focus_webview();
                self.pump();
            }
            // Minimising and restoring are noticed here.
            Event::WindowEvent { event: WindowEvent::Focused(false) | WindowEvent::Resized(_), .. } => self.pump(),
            Event::LoopDestroyed => self.destroy(),
            _ => {}
        }
        self.release_if_due();
        *control_flow = self.flow();
    }

    /// A deadline was reached. Most are only due for a level push or a step of
    /// the icon, which need no look at the rest of the shared state.
    fn timer(&mut self) {
        let now = Instant::now();
        let full = if self.shown == Shown::Hidden {
            now.duration_since(self.last_status) >= HIDDEN_POLL
        } else {
            now >= self.pump_at()
        };
        if full {
            self.pump();
        } else {
            self.push_level(now);
        }
        self.move_icon();
    }

    /// When the shown window needs the next full pump if nothing wakes it: for
    /// the status, a card or closing deadline, or the device list.
    fn pump_at(&self) -> Instant {
        let mut at = self.last_status + STATUS_EVERY;
        if let Shown::Leaving(end) | Shown::Card(end) = self.shown {
            at = at.min(end);
        }
        if self.devices_wanted && self.visible {
            at = at.min(self.next_device_poll);
        }
        at
    }

    /// First event of the loop: tray, hotkeys and the helper threads are
    /// created here so they live on (and report to) the loop thread.
    fn init(&mut self) {
        // Registry read once; the tray menu and the device list come next.
        self.shared.reload_autostart();
        self.shared.refresh_devices();
        let enabled = self.shared.lock().settings.enabled;
        let tray = Tray::create(&self.shared, enabled);
        let tray_present = tray.present();
        self.tray = Some(tray);
        self.hotkeys = hotkeys::install(&self.shared);

        let shared = self.shared.clone();
        self.instance.on_show_request(move || {
            log::event("second launch asked for the window");
            shared.show_window();
        });
        if let Some(secs) = self.exit_after {
            let shared = self.shared.clone();
            let _ = std::thread::Builder::new().name("duoear-exit-after".into()).spawn(move || {
                std::thread::sleep(Duration::from_secs(secs));
                log::event("--exit-after elapsed");
                shared.quit();
            });
        }
        // Only the tray icon, unless the window is needed: asked for, nothing
        // set up yet (the page then opens its setup screen), or no tray icon to
        // open it with.
        let unconfigured = self.shared.lock().settings.profiles.is_empty();
        if self.show_at_start || unconfigured || !tray_present {
            self.shared.show_window();
        }
        self.shared.reconcile();
    }

    /// Everything that has to follow the shared state: window commands, the
    /// window's visibility, the tray, the state and level pushes to the page.
    fn pump(&mut self) {
        let now = Instant::now();

        // Window commands from the tray, hotkeys and second launches.
        let cmd = self.shared.lock().window_cmd.take();
        match cmd {
            Some(WindowCmd::Show) => self.show(),
            Some(WindowCmd::Hide) => self.leave(),
            Some(WindowCmd::Close) => {
                self.exiting = true;
                return;
            }
            None => {}
        }
        if matches!(self.shown, Shown::Leaving(at) | Shown::Card(at) if now >= at) {
            self.hide();
        }
        // A minimised window counts as "not shown" so the tray click restores it.
        let visible = self.shown == Shown::Open && !self.window.is_minimized();
        if visible != self.visible {
            self.visible = visible;
            log::event(if visible { "window shown" } else { "window hidden" });
            if visible {
                // The peak gathered while hidden is old news.
                let _ = self.shared.level();
                self.next_level = now;
                // So is the device list.
                self.next_device_poll = now;
            }
        }
        self.shared.lock().window_visible = visible;

        // --tick: as soon as the session is running.
        if self.start_tick && self.shared.lock().session.is_some() {
            self.start_tick = false;
            self.shared.set_tick(true);
        }

        // Status refresh: at most every 250 ms, sooner when a session just
        // appeared or went away.
        let stale = {
            let c = self.shared.lock();
            c.session.is_some() != c.status.is_some()
        };
        if stale || now.duration_since(self.last_status) >= STATUS_EVERY {
            self.shared.refresh_status();
            self.last_status = now;
        }

        // The device list and Bluetooth links: looked at again at most once a
        // second, only while the page wants the list and can be seen.
        if self.devices_wanted && self.visible && now >= self.next_device_poll {
            self.next_device_poll = now + DEVICE_POLL;
            self.shared.refresh_devices();
        }

        let (settings, busy, tick, status, devices, paired, transports, autostart, setup_requested, bridge_snap, edits, dropouts, reported) = {
            let mut c = self.shared.lock();
            let reported = if self.ui_ready { c.reported.take() } else { None };
            let dropouts = c.session.as_ref().map(|s| s.ctl().underruns.load(Relaxed));
            let setup_requested = self.ui_ready && std::mem::take(&mut c.setup_requested);
            let bridge_snap = if let Some(s) = &c.session {
                let ctl = s.ctl();
                BridgeSnapshot::from_live(
                    c.settings.enabled,
                    ctl.a_active.load(Relaxed),
                    ctl.b_active.load(Relaxed),
                    ctl.effective_offset_ms(),
                    ctl.cushion_ms(),
                    ctl.le_active.load(Relaxed),
                    c.settings.active().map(|p| p.name.clone()),
                )
            } else {
                BridgeSnapshot::from_live(
                    false,
                    false,
                    false,
                    c.settings.offset_ms,
                    duoear::engine::CUSHION_MS,
                    false,
                    c.settings.active().map(|p| p.name.clone()),
                )
            };
            (
                c.settings.clone(),
                c.busy,
                c.tick,
                c.status.clone(),
                c.devices.clone(),
                c.paired.clone(),
                c.transports.clone(),
                c.autostart,
                setup_requested,
                bridge_snap,
                c.offset_edits,
                dropouts,
                reported,
            )
        };
        self.log_devices(&settings, status.as_ref(), dropouts, now);
        self.record_delay(&settings, status.as_ref(), edits, now);
        if settings.lip_sync_bridge {
            if self.bridge.is_none() && !self.bridge_failed {
                match BridgeServer::start(duoear::bridge::DEFAULT_PORT) {
                    Ok(srv) => {
                        log::event(&format!("bridge: listening on 127.0.0.1:{}", srv.port()));
                        self.bridge = Some(srv);
                    }
                    Err(e) => {
                        log::event(&format!("bridge: {e}"));
                        self.bridge_failed = true;
                    }
                }
            }
            if let Some(b) = &self.bridge {
                b.update(bridge_snap);
            }
        } else {
            if self.bridge.take().is_some() {
                log::event("bridge: stopped");
            }
            self.bridge_failed = false;
        }
        self.running = status.is_some();
        self.push_devices(devices.as_deref(), &paired, &transports, &settings.src);
        if let Some(tray) = &mut self.tray {
            tray.follow_language(&self.shared);
            tray.sync(&TrayView {
                enabled: settings.enabled,
                tick,
                tooltip: model::tooltip(settings.enabled, settings.effective_offset(status.as_ref().is_some_and(Status::le_active))),
                devices: devices.clone(),
                needles: [settings.a.clone(), settings.b.clone(), settings.src.clone()],
                profiles: settings.profiles.iter().map(|p| (p.id.clone(), p.name.clone())).collect(),
                active_profile: settings.active_profile.clone(),
                manage_default: settings.manage_default_device,
                le_low_latency: settings.le_low_latency,
                autostart,
            });
        }

        let glance = model::Glance::new(&settings, tick, status.as_ref());
        self.live = settings.tray_live;
        self.face = icon::Face { on: settings.enabled, lost: glance.lost(), level: self.face.level };
        if let Some(tray) = &mut self.tray {
            tray.show_face(self.face);
        }
        // Something changed behind a closed window: say so with a card.
        let news = self.glance.as_ref().and_then(|before| model::note(before, &glance));
        let (news, ends_check) = model::check_news(self.checking, news);
        self.glance = Some(glance);
        // After the look is stored, so the tick going off is not news.
        if ends_check {
            self.end_check(false);
        }
        if let Some(note) = news.filter(|_| settings.tray_notes && matches!(self.shown, Shown::Hidden | Shown::Card(_))) {
            if note["ask"] == true {
                self.asked_ear = if note["ear"] == "L" { model::IDX_LEFT } else { model::IDX_RIGHT };
            }
            self.note_owed = Some(note.to_string());
            self.show_card();
        }

        // State push: only when it differs from what the page already has.
        if self.ui_ready {
            let mut state = model::state_json(&settings, busy, tick, status.as_ref(), devices.as_deref());
            state["settings"] = model::settings_json(
                &settings,
                autostart::SUPPORTED.then_some(autostart),
                devices.as_deref(),
                &self.delay_log.recent(),
            );
            state["lang"] = if duoear::i18n::english() { "en" } else { "tr" }.into();
            let text = state.to_string();
            if self.force_push || self.last_state.as_deref() != Some(text.as_str()) {
                self.eval(&format!("window.duoear&&window.duoear.state({text})"));
                self.last_state = Some(text);
                self.force_push = false;
            }
        }

        if self.ui_ready {
            if let Some(note) = self.note_owed.take() {
                let (x, y) = self.icon_in_window();
                self.eval(&format!("window.duoear&&window.duoear.note({note},{x:.0},{y:.0})"));
            }
            if std::mem::take(&mut self.enter_owed) {
                let (x, y) = self.icon_in_window();
                self.eval(&format!("window.duoear&&window.duoear.enter({x:.0},{y:.0})"));
            }
        }

        if let Some(copied) = reported {
            self.eval(&format!("window.duoear&&window.duoear.reported&&window.duoear.reported({copied})"));
        }

        // After the state push: the setup screen starts from the profiles the
        // page has, and a page that was only just created has none before it.
        if setup_requested {
            self.eval("window.duoear&&window.duoear.openSetup&&window.duoear.openSetup()");
        }

        self.push_level(now);
    }

    /// Writes changes of the three devices and of the dropout count to the log.
    fn log_devices(&mut self, settings: &Settings, status: Option<&Status>, dropouts: Option<u32>, now: Instant) {
        for (line, logged) in model::device_lines(settings, status).into_iter().zip(&mut self.logged_devices) {
            if *logged != line {
                log::event(&line);
                *logged = line;
            }
        }
        let count = dropouts.unwrap_or(0);
        let (logged, at) = self.logged_dropouts;
        if count < logged {
            // A new session counts from zero.
            self.logged_dropouts = (0, None);
        } else if count > logged && at.map_or(true, |at| now.duration_since(at) >= DROPOUT_LOG) {
            log::event(&format!("dropouts: {count}"));
            self.logged_dropouts = (count, Some(now));
        }
    }

    /// Feeds the record of Bluetooth delays.
    fn record_delay(&mut self, settings: &Settings, status: Option<&Status>, edits: u64, now: Instant) {
        let ears = [status.map(|s| &s.a), status.map(|s| &s.b)].map(|d| {
            d.and_then(|d| Some(delays::Playing { link: model::bt_link(d)?, device: d.name.clone()? }))
        });
        let events = self.tracker.observe(&delays::Seen {
            ears,
            delay: settings.effective_offset(status.is_some_and(Status::le_active)),
            edits,
            profile: settings.active_profile.as_deref(),
            now,
        });
        self.delay_log.add(events);
    }

    /// The check on the card: the tick is on while it runs.
    fn note_check(&mut self, step: CheckStep) {
        match step {
            CheckStep::Start => {
                if matches!(self.shown, Shown::Card(_)) && !self.checking {
                    log::event("check: started");
                    self.checking = true;
                    self.shared.set_tick(true);
                    self.shown = Shown::Card(Instant::now() + CHECK_LIMIT);
                    self.settle_glance();
                }
            }
            CheckStep::Confirm => {
                if self.checking {
                    let delay = {
                        let c = self.shared.lock();
                        c.settings.effective_offset(c.status.as_ref().is_some_and(Status::le_active))
                    };
                    log::event(&format!("check: confirmed at {delay} ms"));
                    let events = self.tracker.confirm(self.asked_ear, delay);
                    self.delay_log.add(events);
                    self.end_check(false);
                }
            }
            CheckStep::End => self.end_check(false),
        }
    }

    /// Ends a check, if one runs. The tick goes off unless the window opens.
    fn end_check(&mut self, keep_tick: bool) {
        if !std::mem::take(&mut self.checking) {
            return;
        }
        log::event("check: over");
        if !keep_tick {
            self.shared.set_tick(false);
        }
        if matches!(self.shown, Shown::Card(_)) {
            self.shown = Shown::Card(Instant::now() + CARD_LIMIT);
        }
        self.settle_glance();
    }

    fn settle_glance(&mut self) {
        let (tick, offset) = {
            let c = self.shared.lock();
            (c.tick, c.settings.effective_offset(c.status.as_ref().is_some_and(Status::le_active)))
        };
        if let Some(glance) = &mut self.glance {
            glance.settle(tick, offset);
        }
    }

    /// Level push, about 60 times a second while shown and running. Silence is
    /// sent once: the page treats a level it has not heard of for a while as zero.
    fn push_level(&mut self, now: Instant) {
        if self.shown == Shown::Hidden || !self.ui_ready || now < self.next_level {
            return;
        }
        self.next_level = now + LEVEL_EVERY;
        match self.shared.level() {
            Some(v) => {
                // What "{v:.3}" would not print as 0.000.
                let sound = v >= 0.0005;
                if sound || self.level_active {
                    self.eval(&format!("window.duoear&&window.duoear.level({v:.3})"));
                    self.level_pushes += 1;
                }
                self.level_active = sound;
                self.icon_level(v, now);
                self.level_max = self.level_max.max(v);
            }
            None if self.level_active => {
                self.eval("window.duoear&&window.duoear.level(0)");
                self.level_active = false;
            }
            None => {}
        }
    }

    /// Brings the window on screen, building the webview the first time. An
    /// opening (it was hidden or minimised) puts it next to the tray.
    fn show(&mut self) {
        if self.webview.is_none() && !self.create_webview(true) {
            return;
        }
        // The open window has its own tick key: the tick stays as it is.
        self.end_check(true);
        let opening = self.shown != Shown::Open || self.window.is_minimized();
        self.window.set_minimized(false);
        if opening {
            // On its way out it is still in place, and simply turns round.
            if !matches!(self.shown, Shown::Leaving(_)) {
                self.place_by_tray(FULL, TRAY_MARGIN);
            }
            self.enter_owed = true;
            self.note_owed = None;
        }
        self.shown = Shown::Open;
        self.set_webview_visible(true);
        self.window.set_visible(true);
        self.window.set_focus();
        self.focus_webview();
    }

    /// Asks the page for its closing animation; [`App::hide`] follows it.
    fn leave(&mut self) {
        if self.shown != Shown::Open {
            return;
        }
        if !self.ui_ready || self.window.is_minimized() {
            self.hide();
            return;
        }
        self.shown = Shown::Leaving(Instant::now() + LEAVE_LIMIT);
        let (x, y) = self.icon_in_window();
        self.eval(&format!("window.duoear&&window.duoear.leave({x:.0},{y:.0})"));
    }

    /// Takes the window off the screen, open or card.
    fn hide(&mut self) {
        self.end_check(false);
        // The card was shown behind tao's back (see `show_card`), so it has to
        // be hidden the same way; for the open window both are needed.
        #[cfg(windows)]
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            let _ = ShowWindow(self.hwnd(), SW_HIDE);
        }
        self.window.set_visible(false);
        self.set_webview_visible(false);
        self.shown = Shown::Hidden;
        self.enter_owed = false;
        self.last_icon = Instant::now();
        self.hidden_since = Some(self.last_icon);
    }

    /// When the webview of the hidden window is to be dropped.
    fn release_at(&self) -> Option<Instant> {
        let hidden = self.hidden_since.filter(|_| self.shown == Shown::Hidden);
        model::release_at(self.webview.is_some(), hidden, self.page_busy)
    }

    /// Drops the webview of a window that has been hidden long enough, which
    /// ends the WebView2 processes, and forgets all the page was told so that
    /// the next one is told everything. Never called from the webview's own
    /// callback.
    fn release_if_due(&mut self) {
        if !self.release_at().is_some_and(|at| Instant::now() >= at) {
            return;
        }
        self.webview = None;
        self.page_again = true;
        self.destroy_webview_windows();
        self.ui_ready = false;
        self.force_push = false;
        self.last_state = None;
        self.devices_wanted = false;
        self.force_devices = false;
        self.picker_from = None;
        self.last_picker = None;
        self.enter_owed = false;
        self.note_owed = None;
        self.level_active = false;
        log::event("webview released");
    }

    /// wry leaves the window that held a dropped webview behind (it destroys it
    /// only for child webviews), so one would pile up per release.
    fn destroy_webview_windows(&self) {
        #[cfg(windows)]
        unsafe {
            use windows::core::w;
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, FindWindowExW};
            loop {
                let child = FindWindowExW(self.hwnd(), HWND::default(), w!("WRY_WEBVIEW"), None);
                if child.0 == 0 || DestroyWindow(child).is_err() {
                    break;
                }
                log::event("webview window destroyed");
            }
        }
    }

    /// Shows the window as the small card by the tray, without taking the focus
    /// from the program the user is in.
    fn show_card(&mut self) {
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
            // No message box for a card: the user did not ask for the window.
            if self.webview.is_none() && !self.create_webview(false) {
                self.note_owed = None;
                return;
            }
            if !matches!(self.shown, Shown::Card(_)) {
                self.place_by_tray(CARD, 0.0);
                self.set_webview_visible(true);
                // tao would activate the window.
                let _ = unsafe { ShowWindow(self.hwnd(), SW_SHOWNOACTIVATE) };
            }
            self.shown = Shown::Card(Instant::now() + CARD_LIMIT);
        }
        #[cfg(not(windows))]
        {
            self.note_owed = None;
        }
    }

    #[cfg(windows)]
    fn hwnd(&self) -> windows::Win32::Foundation::HWND {
        windows::Win32::Foundation::HWND(self.window.hwnd() as _)
    }

    /// Lets the page know whether anyone can see it, so it stops drawing when not.
    /// A hidden webview is also asked to hold on to less memory.
    fn set_webview_visible(&self, on: bool) {
        if let Some(webview) = &self.webview {
            let _ = webview.set_visible(on);
            #[cfg(windows)]
            let _ = webview.set_memory_usage_level(if on { MemoryUsageLevel::Normal } else { MemoryUsageLevel::Low });
        }
    }

    /// The tray icon's middle in the page's coordinates, which is where the
    /// page's animations start and end. Without an icon: the bottom right corner.
    fn icon_in_window(&self) -> (f64, f64) {
        let size = if matches!(self.shown, Shown::Card(_)) { CARD } else { FULL };
        match (self.tray.as_ref().and_then(Tray::center), self.window.outer_position()) {
            (Some((x, y)), Ok(at)) => {
                let k = self.window.scale_factor();
                (f64::from(x - at.x) / k, f64::from(y - at.y) / k)
            }
            _ => (size.width, size.height),
        }
    }

    /// One step of the icon's motion while the window is closed.
    fn move_icon(&mut self) {
        let now = Instant::now();
        if self.shown != Shown::Hidden || now < self.next_icon {
            return;
        }
        self.next_icon = now + ICON_EVERY;
        let level = self.shared.level().unwrap_or(0.0);
        self.icon_level(level, now);
    }

    /// Feeds the icon a level; whoever reads the level passes it on, because
    /// reading takes it.
    fn icon_level(&mut self, level: f32, now: Instant) {
        if now.duration_since(self.last_icon) < ICON_EVERY / 2 {
            return;
        }
        let dt = now.duration_since(self.last_icon).as_secs_f32();
        self.last_icon = now;
        let level = self.meter.push(level, dt);
        self.face.level = if self.live && self.face.on { level } else { 0 };
        if let Some(tray) = &mut self.tray {
            tray.show_face(self.face);
        }
    }

    /// Gives the window this inner size and moves it to the bottom right of the
    /// work area of the tray icon's monitor. The window has no frame, so its
    /// inner size is all of it.
    fn place_by_tray(&self, size: LogicalSize<f64>, margin: f64) {
        let work = work_area(self.tray.as_ref().and_then(Tray::center));
        // Twice: moving to a monitor with another scale factor resizes the window.
        for _ in 0..2 {
            self.window.set_inner_size(size);
            let Some(work) = work else { return };
            let scale = self.window.scale_factor();
            let size = size.to_physical::<u32>(scale);
            let margin = (margin * scale).round() as i32;
            let (x, y) = model::corner_position(work, size.width as i32, size.height as i32, margin);
            self.window.set_outer_position(PhysicalPosition::new(x, y));
        }
    }

    /// Builds the webview on the UI thread. On failure the window stays hidden,
    /// the next opening tries again and the user is told if `tell`; without a
    /// tray icon there is no next opening, so the program quits.
    fn create_webview(&mut self, tell: bool) -> bool {
        // A new page starts without unsaved edits.
        self.page_busy = false;
        let (window, shared, proxy) = (self.window.clone(), self.shared.clone(), self.proxy.clone());
        let builder = WebViewBuilder::new_with_web_context(&mut self.web_context)
            .with_transparent(true)
            .with_background_color((0, 0, 0, 0))
            .with_devtools(cfg!(debug_assertions))
            .with_hotkeys_zoom(false)
            .with_initialization_script(if self.page_again { "window.duoearAgain=true" } else { "" })
            .with_html(HTML)
            .with_ipc_handler(move |req| handle_ipc(req.body(), &window, &shared, &proxy));
        #[cfg(windows)]
        let builder = builder.with_default_context_menus(false).with_browser_accelerator_keys(false);
        match builder.build(&*self.window) {
            Ok(webview) => {
                log::event("webview created");
                self.webview = Some(webview);
                true
            }
            Err(e) => {
                log::event(&format!("webview could not be created: {e}"));
                self.window.set_visible(false);
                self.destroy_webview_windows();
                if tell {
                    webview_missing_message();
                }
                if !self.tray.as_ref().is_some_and(|t| t.present()) {
                    self.shared.quit();
                }
                false
            }
        }
    }

    fn focus_webview(&self) {
        if let Some(webview) = &self.webview {
            let _ = webview.focus();
        }
    }

    /// Pushes the output device list to the page once it asked for it, when it
    /// differs from the one the page has and once after each request. Cheap
    /// when nothing changed: the list is rebuilt only if the listed devices,
    /// the Bluetooth links or the sink needle changed. Waits while no list has
    /// been read yet.
    fn push_devices(
        &mut self,
        devices: Option<&[String]>,
        paired: &[PairedDevice],
        transports: &[(String, Transport)],
        src: &str,
    ) {
        if !self.ui_ready || !self.devices_wanted {
            return;
        }
        let Some(devices) = devices else { return };
        let same_inputs = self.picker_from.as_ref().is_some_and(|(d, p, t, s)| {
            d.as_slice() == devices && p.as_slice() == paired && t.as_slice() == transports && s == src
        });
        if same_inputs && !self.force_devices {
            return;
        }
        let picker = model::picker_entries(devices, paired, transports, src);
        if self.force_devices || self.last_picker.as_ref() != Some(&picker) {
            let json = model::picker_json(&picker);
            self.eval(&format!("window.duoear&&window.duoear.devices({json})"));
            self.last_picker = Some(picker);
        }
        self.force_devices = false;
        self.picker_from = Some((devices.to_vec(), paired.to_vec(), transports.to_vec(), src.to_string()));
    }

    /// When the loop has to run again if nothing wakes it.
    fn deadline(&self) -> Option<Instant> {
        if self.shown != Shown::Hidden {
            let at = self.pump_at();
            return Some(if self.ui_ready && self.running { at.min(self.next_level) } else { at });
        }
        // Closed but playing: the icon moves, and a lost device is noticed.
        let poll = self.running.then(|| if self.live { self.next_icon } else { self.last_status + HIDDEN_POLL });
        [poll, self.release_at()].into_iter().flatten().min()
    }

    fn flow(&self) -> ControlFlow {
        if self.exiting {
            return ControlFlow::Exit;
        }
        let at = self.deadline();
        match &self.alarm {
            Some(alarm) => {
                alarm.set(at);
                ControlFlow::Wait
            }
            None => at.map_or(ControlFlow::Wait, ControlFlow::WaitUntil),
        }
    }

    fn eval(&mut self, script: &str) {
        let Some(webview) = &self.webview else { return };
        if let Err(e) = webview.evaluate_script(script) {
            self.script_errors += 1;
            if self.script_errors <= 3 {
                log::event(&format!("evaluate_script failed: {e}"));
            }
        }
    }

    /// The close button / X: hide to the tray, or quit when there is no tray
    /// icon (so the program cannot become unreachable).
    fn close_to_tray(&mut self) {
        if self.shared.lock().quitting {
            return;
        }
        if self.tray.as_ref().is_some_and(|t| t.present()) {
            self.leave();
            self.shared.lock().window_visible = false;
            log::event("window closed to tray");
        } else {
            self.shared.quit();
        }
    }

    /// Last event of the loop (`run` never returns): stop the session, save,
    /// and take the tray icon and the hotkeys down properly.
    fn destroy(&mut self) {
        let pictures = self.tray.as_ref().map_or(0, |t| t.pictures);
        log::event(&format!(
            "level pushes: {}, largest level: {:.3}, icon pictures: {pictures}",
            self.level_pushes, self.level_max
        ));
        self.bridge = None;
        self.shared.shutdown();
        // What was changed in this connection, and everything still unwritten.
        let events = self.tracker.finish();
        self.delay_log.add(events);
        self.delay_log.close();
        self.tray = None;
        self.hotkeys = None;
        log::event("exit");
    }
}
