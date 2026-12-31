//! "Report a problem": gathers what helps to find a fault into one plain
//! English text and puts it on the clipboard. Nothing is sent anywhere; the
//! user pastes it, or not. No profile names and no user folder go in.

use crate::log;
use crate::state::Shared;
use duoear::bluetooth::link_state;
use duoear::transport::{transport_of, uses_classic_link};
use duoear::{DeviceState, DeviceStatus, Settings, Status, Transport};
use std::sync::Arc;

/// The only address the program ever opens.
const ISSUES_URL: &str = "https://github.com/kaanvega/duoear/issues/new";

/// One output device as the report lists it.
pub struct Output {
    pub name: String,
    pub format: String,
    pub transport: Option<Transport>,
    /// The classic Bluetooth link, where it says something.
    pub link: Option<bool>,
}

/// Everything the report is written from.
pub struct Facts {
    pub os: String,
    pub webview: String,
    pub language: String,
    pub settings: Settings,
    pub status: Option<Status>,
    pub cushion_ms: Option<f64>,
    pub dropouts: Option<u32>,
    pub outputs: Vec<Output>,
    pub recent: Vec<i32>,
    pub events: Vec<String>,
}

fn transport_word(t: Option<Transport>) -> &'static str {
    match t {
        None => "unknown",
        Some(Transport::Wired) => "wired",
        Some(Transport::Classic) => "Bluetooth classic",
        Some(Transport::HandsFree) => "Bluetooth hands-free",
        Some(Transport::LeAudio) => "Bluetooth LE Audio",
        Some(Transport::Bluetooth) => "Bluetooth",
    }
}

fn device_line(what: &str, needle: &str, d: Option<&DeviceStatus>) -> String {
    let chosen = if needle.trim().is_empty() { "(none)" } else { needle };
    let Some(d) = d else { return format!("{what}: {chosen}") };
    let state = match &d.state {
        DeviceState::Playing => "playing".to_string(),
        DeviceState::Missing => "missing".to_string(),
        DeviceState::Error(e) => format!("error: {e}"),
    };
    let stream = match &d.game_stream {
        Some(Ok(us)) => format!(", low latency period {:.1} ms", f64::from(*us) / 1000.0),
        Some(Err(e)) => format!(", no low latency stream: {e}"),
        None => String::new(),
    };
    let name = d.name.as_deref().unwrap_or("-");
    format!("{what}: {chosen} -> {name} [{}] {state}{stream}", transport_word(d.transport))
}

/// The report itself.
pub fn text(f: &Facts) -> String {
    let s = &f.settings;
    let status = f.status.as_ref();
    let delay_le = s.offset_le_ms.map_or("not set".to_string(), |ms| format!("{ms} ms"));
    let mut lines = vec![
        format!("DuoEar {}", env!("CARGO_PKG_VERSION")),
        format!("System: {}", f.os),
        format!("WebView2: {}", f.webview),
        format!("Language: {}", f.language),
        String::new(),
        "Settings".to_string(),
        format!("delay: {} ms, LE Audio delay: {delay_le}", s.offset_ms),
        format!("channels: {}, volume left {}%, right {}%", if s.mono { "mono" } else { "stereo" }, s.vol[1], s.vol[0]),
        format!(
            "locked: {}, low latency: {}, manage output: {}, bridge: {}, profiles: {}",
            s.locked, s.le_low_latency, s.manage_default_device, s.lip_sync_bridge, s.profiles.len()
        ),
        String::new(),
        "Outputs".to_string(),
    ];
    for o in &f.outputs {
        let link = match o.link {
            Some(true) => ", link up",
            Some(false) => ", link down",
            None => "",
        };
        lines.push(format!("{}: {}, {}{link}", o.name, o.format, transport_word(o.transport)));
    }
    lines.extend([
        String::new(),
        "Chosen devices".to_string(),
        device_line("source", &s.src, status.map(|x| &x.sink)),
        device_line("left", &s.b, status.map(|x| &x.b)),
        device_line("right", &s.a, status.map(|x| &x.a)),
        String::new(),
        "Session".to_string(),
    ]);
    match status {
        None => lines.push("not running".to_string()),
        Some(x) => {
            if let Some(e) = &x.default_device_error {
                lines.push(format!("default output: {e}"));
            }
            lines.push(format!("default output taken over: {}", x.default_device_managed));
        }
    }
    if let (Some(ms), Some(dropouts)) = (f.cushion_ms, f.dropouts) {
        lines.push(format!("buffer: {ms:.1} ms, dropouts: {dropouts}"));
    }
    let recent: Vec<String> = f.recent.iter().map(i32::to_string).collect();
    lines.push(format!("recent delays (ms, newest first): {}", if recent.is_empty() { "none".into() } else { recent.join(", ") }));
    lines.push(String::new());
    lines.push("Events".to_string());
    lines.extend(f.events.iter().cloned());
    lines.join("\n") + "\n"
}

/// Replaces the user's folder (which holds the user name) wherever an error
/// or log line carries it, however the slashes are written.
pub fn redact(text: &str, profile_dir: &str) -> String {
    let dir = profile_dir.trim_end_matches(['\\', '/']);
    // A drive root or nothing would blank far too much.
    if dir.len() <= 3 {
        return text.to_string();
    }
    let mut out = text.to_string();
    for form in [dir.replace('\\', "\\\\"), dir.to_string(), dir.replace('\\', "/")] {
        // ASCII lowering keeps every byte position.
        let needle = form.to_ascii_lowercase();
        while let Some(at) = out.to_ascii_lowercase().find(&needle) {
            out.replace_range(at..at + needle.len(), "~");
        }
    }
    out
}

fn profile_dir() -> String {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var(var).unwrap_or_default()
}

#[cfg(windows)]
fn os_text() -> String {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let Ok(key) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion") else {
        return "Windows (version unreadable)".into();
    };
    let read = |name: &str| key.get_value::<String, _>(name).unwrap_or_default();
    let build = read("CurrentBuildNumber");
    // The product name in the registry still says 10 on Windows 11.
    let major = if build.parse::<u32>().is_ok_and(|b| b >= 22000) { 11 } else { 10 };
    let revision = key.get_value::<u32, _>("UBR").unwrap_or(0);
    format!("Windows {major} {} (build {build}.{revision})", read("DisplayVersion"))
}

#[cfg(not(windows))]
fn os_text() -> String {
    std::env::consts::OS.to_string()
}

/// Reads the machine and the shared state. Slow (device enumeration), so it
/// runs on a helper thread and holds the lock only to copy.
fn gather(shared: &Shared, recent: Vec<i32>) -> Facts {
    let (settings, status, ctl) = {
        let c = shared.lock();
        (c.settings.clone(), c.status.clone(), c.session.as_ref().map(|s| s.ctl()))
    };
    let transports = duoear::transport::render_transports();
    let paired = duoear::bluetooth::paired_devices();
    let outputs = duoear::session::output_formats()
        .into_iter()
        .map(|(name, format)| {
            let transport = transport_of(&transports, &name);
            let link = link_state(&name, &paired).filter(|_| uses_classic_link(transport));
            Output { name, format, transport, link }
        })
        .collect();
    let language = format!("{} ({})", settings.language.code(), if duoear::i18n::english() { "en" } else { "tr" });
    Facts {
        os: os_text(),
        webview: wry::webview_version().unwrap_or_else(|e| format!("unknown: {e}")),
        language,
        cushion_ms: ctl.as_ref().map(|c| c.cushion_ms()),
        dropouts: ctl.as_ref().map(|c| c.underruns.load(std::sync::atomic::Ordering::Relaxed)),
        settings,
        status,
        outputs,
        recent,
        events: log::recent(),
    }
}

/// Puts `text` on the clipboard, retrying while another program holds it.
#[cfg(windows)]
fn copy(text: &str) -> Result<(), String> {
    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};

    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.replace('\n', "\r\n").encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: the clipboard needs an owner window of this thread; the memory is
    // allocated for exactly `wide`, and belongs to the system once it is set.
    unsafe {
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None,
        );
        if window.0 == 0 {
            return Err("no clipboard window".into());
        }
        let result = (|| -> Result<(), String> {
            let mut tries = 0;
            while let Err(e) = OpenClipboard(window) {
                tries += 1;
                if tries == 10 {
                    return Err(format!("clipboard busy: {e}"));
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let set = (|| -> Result<(), String> {
                EmptyClipboard().map_err(|e| e.to_string())?;
                let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).map_err(|e| e.to_string())?;
                let target = GlobalLock(memory).cast::<u16>();
                if target.is_null() {
                    let _ = GlobalFree(memory);
                    return Err("could not lock memory".into());
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), target, wide.len());
                // Reports an error once the lock count reaches zero.
                let _ = GlobalUnlock(memory);
                if let Err(e) = SetClipboardData(CF_UNICODETEXT, HANDLE(memory.0 as isize)) {
                    let _ = GlobalFree(memory);
                    return Err(e.to_string());
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            set
        })();
        let _ = DestroyWindow(window);
        result
    }
}

#[cfg(not(windows))]
fn copy(text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("pbcopy")
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let written = child.stdin.take().map_or(Ok(()), |mut i| i.write_all(text.as_bytes()));
    let status = child.wait().map_err(|e| e.to_string())?;
    written.map_err(|e| e.to_string())?;
    status.success().then_some(()).ok_or_else(|| "pbcopy failed".into())
}

/// Builds the report and copies it, on a helper thread; the outcome reaches
/// the page through [`Shared::report_done`].
pub fn start(shared: &Arc<Shared>, recent: Vec<i32>) {
    let me = shared.clone();
    let spawned = std::thread::Builder::new().name("duoear-report".into()).spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            copy(&redact(&text(&gather(&me, recent)), &profile_dir()))
        }))
        .unwrap_or_else(|_| Err("panic".into()));
        match &done {
            Ok(()) => log::event("report: copied"),
            Err(e) => log::event(&format!("report: {e}")),
        }
        me.report_done(done.is_ok());
    });
    if spawned.is_err() {
        shared.report_done(false);
    }
}

/// Opens the page for a new issue in the browser.
pub fn open_issues() {
    log::event("report: opening the issue page");
    let _ = std::thread::Builder::new().name("duoear-open".into()).spawn(|| {
        #[cfg(windows)]
        unsafe {
            use windows::core::{w, HSTRING, PCWSTR};
            use windows::Win32::Foundation::HWND;
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            let _com = duoear::wincom::ComGuard::new();
            let url = HSTRING::from(ISSUES_URL);
            ShellExecuteW(HWND::default(), w!("open"), &url, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        }
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new("open").arg(ISSUES_URL).status();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use duoear::Profile;

    fn facts() -> Facts {
        let settings = Settings {
            src: "Realtek".into(),
            a: "EarPods".into(),
            b: String::new(),
            offset_ms: 185,
            profiles: vec![Profile::new("p1", "Gizli Profil", "Phonak", "EarPods")],
            active_profile: Some("p1".into()),
            ..Settings::default()
        };
        let sink = DeviceStatus {
            needle: "Realtek".into(),
            name: Some("Realtek Digital Output".into()),
            state: DeviceState::Playing,
            transport: Some(Transport::Wired),
            game_stream: Some(Ok(2667)),
        };
        let a = DeviceStatus { state: DeviceState::Error("boom".into()), game_stream: Some(Err("busy".into())), ..sink.clone() };
        Facts {
            os: "Windows 11 (build 26100.1)".into(),
            webview: "140.0".into(),
            language: "auto (en)".into(),
            settings,
            status: Some(Status { sink, a: a.clone(), b: a, default_device_managed: true, default_device_error: None }),
            cushion_ms: Some(6.2),
            dropouts: Some(3),
            outputs: vec![Output { name: "Aid".into(), format: "48000 Hz, 2 channels, F32".into(), transport: Some(Transport::Classic), link: Some(true) }],
            recent: vec![185, 190],
            events: vec!["[   1.000] devices: sink".into()],
        }
    }

    #[test]
    fn the_report_holds_the_facts_and_no_profile_name() {
        let text = text(&facts());
        for part in [
            concat!("DuoEar ", env!("CARGO_PKG_VERSION")),
            "Windows 11 (build 26100.1)",
            "WebView2: 140.0",
            "delay: 185 ms, LE Audio delay: not set",
            "profiles: 1",
            "Aid: 48000 Hz, 2 channels, F32, Bluetooth classic, link up",
            "source: Realtek -> Realtek Digital Output [wired] playing, low latency period 2.7 ms",
            "left: (none)",
            "error: boom, no low latency stream: busy",
            "buffer: 6.2 ms, dropouts: 3",
            "recent delays (ms, newest first): 185, 190",
            "[   1.000] devices: sink",
        ] {
            assert!(text.contains(part), "{part:?} missing in\n{text}");
        }
        assert!(!text.contains("Gizli"), "{text}");
    }

    #[test]
    fn the_user_folder_is_taken_out_however_it_is_written() {
        let text = r#"a C:\Users\Ali\x b c:/users/ali/y c "C:\\Users\\Ali\\z""#;
        assert_eq!(redact(text, r"C:\Users\Ali"), r#"a ~\x b ~/y c "~\\z""#);
        assert_eq!(redact(text, ""), text);
        assert_eq!(redact(text, r"C:\"), text, "a drive root is not a user folder");
    }
}
