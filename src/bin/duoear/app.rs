//! The window: a frameless transparent tao window hosting the HTML UI
//! (`ui/index.html`) in a wry webview, and the one event loop that keeps window,
//! webview, tray and shared state in step.
//!
//! UI -> host messages (`window.ipc.postMessage`) arrive on the UI thread and
//! are handled right in the webview's IPC callback (see [`handle_ipc`]); that
//! callback never blocks. Everything else happens in [`App::pump`], which runs
//! on every wake (any thread can wake the loop through [`Shared`]) and on a
//! timer while the window is shown. While the window is hidden the loop just
//! waits: whatever matters then (tray, hotkeys, second launch) arrives as a wake.

use crate::hotkeys::{self, Hotkeys};
use crate::icon;
use crate::instance::Guard;
use crate::log;
use crate::model::{self, Command, PickerDevice};
use crate::state::{Shared, WindowCmd};
use crate::tray::{Tray, TrayView};
use crate::Args;
use duoear::bluetooth::PairedDevice;
use duoear::Settings;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Icon, Window, WindowBuilder};
use wry::{WebContext, WebView, WebViewBuilder};

#[cfg(windows)]
use tao::platform::windows::WindowBuilderExtWindows;
#[cfg(windows)]
use wry::WebViewBuilderExtWindows;

/// The finished UI, embedded in the exe.
const HTML: &str = include_str!("../../../ui/index.html");

/// Level push interval while the window is shown and a session runs.
const LEVEL_EVERY: Duration = Duration::from_millis(16);
/// Longest a status refresh is put off (hot-plug changes show up within this).
const STATUS_EVERY: Duration = Duration::from_millis(250);
/// Poll interval while the window is shown but there is nothing to meter.
const IDLE_POLL: Duration = Duration::from_millis(250);
/// How often the device list and the Bluetooth links are looked at while the
/// page wants the list (the Bluetooth query takes a few ms).
const DEVICE_POLL: Duration = Duration::from_secs(1);

/// Events sent into the event loop from other threads and from the IPC callback.
#[derive(Debug, Clone, Copy)]
enum UserEvent {
    /// Something in the shared state changed: run the pump.
    Wake,
    /// The page sent `ready`.
    UiReady,
    /// The page sent `devices`: it wants the list of output devices.
    DevicesRequested,
    /// The page sent `devices:off`: it does not want the list any more.
    DevicesNotWanted,
    /// Answer the page with a state push even if nothing changed (after a
    /// `profile:save`, which can be refused).
    PushState,
    /// The page's close button.
    CloseButton,
}

/// Builds the window and the webview, then runs the event loop until the
/// program quits. Returns only when the window or the webview could not be
/// created (settings are saved and the session is stopped by then).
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
        .with_inner_size(LogicalSize::new(420.0, 716.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_visible(!args.minimized)
        .with_window_icon(Icon::from_rgba(icon::rgba(64, true), 64, 64).ok());
    // The DWM shadow of an undecorated window would be drawn around the whole
    // (transparent) window instead of around the UI panel.
    #[cfg(windows)]
    let window_builder = window_builder.with_undecorated_shadow(false);
    let window = match window_builder.build(&event_loop) {
        Ok(w) => Rc::new(w),
        Err(e) => {
            log::event(&format!("window could not be created: {e}"));
            shared.shutdown();
            return;
        }
    };

    let data_dir = webview_data_dir();
    if let Some(dir) = &data_dir {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut web_context = WebContext::new(data_dir);
    let (ipc_window, ipc_shared, ipc_proxy) = (window.clone(), shared.clone(), proxy.clone());
    let webview_builder = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_transparent(true)
        .with_background_color((0, 0, 0, 0))
        .with_devtools(cfg!(debug_assertions))
        .with_hotkeys_zoom(false)
        .with_html(HTML)
        .with_ipc_handler(move |req| handle_ipc(req.body(), &ipc_window, &ipc_shared, &ipc_proxy));
    #[cfg(windows)]
    let webview_builder = webview_builder.with_default_context_menus(false).with_browser_accelerator_keys(false);
    let webview = match webview_builder.build(&*window) {
        Ok(w) => w,
        Err(e) => {
            log::event(&format!("webview could not be created: {e}"));
            webview_missing_message();
            shared.shutdown();
            return;
        }
    };
    log::event("webview created");

    let mut app = App {
        shared,
        window,
        webview,
        _web_context: web_context,
        instance,
        tray: None,
        hotkeys: None,
        exit_after: args.exit_after,
        start_tick: args.tick,
        started_minimized: args.minimized,
        ui_ready: false,
        force_push: false,
        last_state: None,
        devices_wanted: false,
        force_devices: false,
        next_device_poll: Instant::now(),
        picker_from: None,
        last_picker: None,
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
                w!("DuoEar'ın çalışması için Microsoft Edge WebView2 Runtime gerekiyor. Lütfen yükleyip DuoEar'ı yeniden başlatın."),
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
        Command::WinDrag => {
            let _ = window.drag_window();
        }
        Command::WinMin => window.set_minimized(true),
        Command::WinClose => {
            let _ = proxy.send_event(UserEvent::CloseButton);
        }
    }
}

struct App {
    shared: Arc<Shared>,
    window: Rc<Window>,
    webview: WebView,
    /// Must outlive the webview.
    _web_context: WebContext,
    /// Keeps the single-instance lock; also hands us second-launch requests.
    instance: Guard,
    /// Created at `StartCause::Init`, on this thread.
    tray: Option<Tray>,
    hotkeys: Option<Hotkeys>,
    exit_after: Option<u64>,
    /// `--tick`: switch the test tick on as soon as the session runs.
    start_tick: bool,
    started_minimized: bool,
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
    /// Bluetooth links and the sink needle. The list is only rebuilt when these change.
    picker_from: Option<(Vec<String>, Vec<PairedDevice>, String)>,
    /// The device list last pushed to the page.
    last_picker: Option<Vec<PickerDevice>>,
    /// Window shown and not minimised (what `Core::window_visible` mirrors).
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
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => self.pump(),
            Event::UserEvent(UserEvent::Wake) => self.pump(),
            Event::UserEvent(UserEvent::UiReady) => {
                log::event("ui ready");
                self.ui_ready = true;
                self.force_push = true;
                self.pump();
            }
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
            Event::WindowEvent { event: WindowEvent::Focused(true), .. } => {
                // So the arrow keys reach the page.
                let _ = self.webview.focus();
                self.pump();
            }
            // Minimising and restoring are noticed here.
            Event::WindowEvent { event: WindowEvent::Focused(false) | WindowEvent::Resized(_), .. } => self.pump(),
            Event::LoopDestroyed => self.destroy(),
            _ => {}
        }
        *control_flow = self.flow();
    }

    /// First event of the loop: tray, hotkeys and the helper threads are
    /// created here so they live on (and report to) the loop thread.
    fn init(&mut self) {
        // Registry read once; the tray menu and the device list come next.
        self.shared.reload_autostart();
        self.shared.refresh_devices();
        let enabled = self.shared.lock().settings.enabled;
        self.tray = Some(Tray::create(&self.shared, enabled));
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
        if self.started_minimized {
            log::event("started minimized: window hidden");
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
            Some(WindowCmd::Show) => {
                self.window.set_visible(true);
                self.window.set_minimized(false);
                self.window.set_focus();
                let _ = self.webview.focus();
            }
            Some(WindowCmd::Hide) => self.window.set_visible(false),
            Some(WindowCmd::Close) => {
                self.exiting = true;
                return;
            }
            None => {}
        }
        // A minimised window counts as "not shown" so the tray click restores it.
        let visible = self.window.is_visible() && !self.window.is_minimized();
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

        let (settings, busy, tick, status, devices, paired, autostart, setup_requested) = {
            let mut c = self.shared.lock();
            let setup_requested = self.ui_ready && std::mem::take(&mut c.setup_requested);
            (c.settings.clone(), c.busy, c.tick, c.status.clone(), c.devices.clone(), c.paired.clone(), c.autostart, setup_requested)
        };
        self.running = status.is_some();
        self.push_devices(devices.as_deref(), &paired, &settings.src);
        if setup_requested {
            self.eval("window.duoear&&window.duoear.openSetup&&window.duoear.openSetup()");
        }
        if let Some(tray) = &mut self.tray {
            tray.sync(&TrayView {
                enabled: settings.enabled,
                tooltip: model::tooltip(settings.enabled, settings.offset_ms),
                devices: devices.clone(),
                needles: [settings.a.clone(), settings.b.clone(), settings.src.clone()],
                profiles: settings.profiles.iter().map(|p| (p.id.clone(), p.name.clone())).collect(),
                active_profile: settings.active_profile.clone(),
                manage_default: settings.manage_default_device,
                autostart,
            });
        }

        // State push: only when it differs from what the page already has.
        if self.ui_ready {
            let text = model::state_json(&settings, busy, tick, status.as_ref(), devices.as_deref()).to_string();
            if self.force_push || self.last_state.as_deref() != Some(text.as_str()) {
                self.eval(&format!("window.duoear&&window.duoear.state({text})"));
                self.last_state = Some(text);
                self.force_push = false;
            }
        }

        // Level push, about 60 times a second while shown and running.
        if self.visible && self.ui_ready && now >= self.next_level {
            self.next_level = now + LEVEL_EVERY;
            match self.shared.level() {
                Some(v) => {
                    self.eval(&format!("window.duoear&&window.duoear.level({v:.3})"));
                    self.level_active = true;
                    self.level_pushes += 1;
                    self.level_max = self.level_max.max(v);
                }
                None if self.level_active => {
                    self.eval("window.duoear&&window.duoear.level(0)");
                    self.level_active = false;
                }
                None => {}
            }
        }
    }

    /// Pushes the output device list to the page once it asked for it, when it
    /// differs from the one the page has and once after each request. Cheap
    /// when nothing changed: the list is rebuilt only if the listed devices,
    /// the Bluetooth links or the sink needle changed. Waits while no list has
    /// been read yet.
    fn push_devices(&mut self, devices: Option<&[String]>, paired: &[PairedDevice], src: &str) {
        if !self.ui_ready || !self.devices_wanted {
            return;
        }
        let Some(devices) = devices else { return };
        let same_inputs =
            self.picker_from.as_ref().is_some_and(|(d, p, s)| d.as_slice() == devices && p.as_slice() == paired && s == src);
        if same_inputs && !self.force_devices {
            return;
        }
        let picker = model::picker_entries(devices, paired, src);
        if self.force_devices || self.last_picker.as_ref() != Some(&picker) {
            let json = model::picker_json(&picker);
            self.eval(&format!("window.duoear&&window.duoear.devices({json})"));
            self.last_picker = Some(picker);
        }
        self.force_devices = false;
        self.picker_from = Some((devices.to_vec(), paired.to_vec(), src.to_string()));
    }

    /// How long the loop may sleep before the pump has to run again.
    fn flow(&self) -> ControlFlow {
        if self.exiting {
            ControlFlow::Exit
        } else if self.visible && self.ui_ready && self.running {
            ControlFlow::WaitUntil(self.next_level)
        } else if self.visible {
            ControlFlow::WaitUntil(Instant::now() + IDLE_POLL)
        } else {
            ControlFlow::Wait
        }
    }

    fn eval(&mut self, script: &str) {
        if let Err(e) = self.webview.evaluate_script(script) {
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
            self.window.set_visible(false);
            self.shared.lock().window_visible = false;
            log::event("window closed to tray");
        } else {
            self.shared.quit();
        }
    }

    /// Last event of the loop (`run` never returns): stop the session, save,
    /// and take the tray icon and the hotkeys down properly.
    fn destroy(&mut self) {
        log::event(&format!("level pushes: {}, largest level: {:.3}", self.level_pushes, self.level_max));
        self.shared.shutdown();
        self.tray = None;
        self.hotkeys = None;
        log::event("exit");
    }
}
