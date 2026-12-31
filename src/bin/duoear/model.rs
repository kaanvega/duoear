//! Small pure helpers (limits, the UI's message format, the state object it
//! receives) kept apart from the window code so they can be unit tested.

use crate::delays::Link;
use duoear::bluetooth::{link_state, PairedDevice};
use duoear::transport::{transport_of, uses_classic_link};
use duoear::settings::{default_profile_name, MAX_PROFILES, MAX_PROFILE_NAME};
use duoear::{t, tf, Language};
use duoear::source::{pick_source, quiet_rank};
use duoear::{DeviceState, DeviceStatus, Profile, Settings, Status, Transport};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub use duoear::source::same_device;

/// Delay range offered by the GUI, in ms. Symmetric: positive delays the right
/// ear (output A), negative delays the left ear (output B).
pub const OFFSET_MIN: i32 = -500;
pub const OFFSET_MAX: i32 = 500;
/// Volume range in percent.
pub const VOL_MAX: i32 = 200;

pub fn clamp_offset(ms: i32) -> i32 {
    ms.clamp(OFFSET_MIN, OFFSET_MAX)
}

pub fn clamp_vol(percent: i32) -> i32 {
    percent.clamp(0, VOL_MAX)
}

/// `current` moved by `delta` ms, kept inside the GUI range.
pub fn step_offset(current: i32, delta: i32) -> i32 {
    clamp_offset(current.saturating_add(delta))
}

/// "180 ms", "-20 ms".
pub fn offset_text(ms: i32) -> String {
    format!("{ms} ms")
}

/// Tray tooltip, e.g. "DuoEar: açık, 180 ms".
pub fn tooltip(enabled: bool, offset_ms: i32) -> String {
    if enabled {
        tf!("DuoEar: açık, {}", "DuoEar: on, {}", offset_text(offset_ms))
    } else {
        t!("DuoEar: kapalı", "DuoEar: off").to_string()
    }
}

/// A rectangle on the desktop in physical px; left or above the primary
/// monitor the numbers are negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Where the top left corner of a `width` x `height` window goes to sit in the
/// bottom right of the work area `work`, `margin` px off its edges. A window
/// too large for the area keeps to its left or top edge.
pub fn corner_position(work: Area, width: i32, height: i32, margin: i32) -> (i32, i32) {
    let x = (work.right - width - margin).max(work.left);
    let y = (work.bottom - height - margin).max(work.top);
    (x, y)
}

/// How long the window stays hidden before its webview is dropped, which ends
/// the WebView2 processes.
pub const RELEASE_AFTER: Duration = Duration::from_secs(60);

/// When the webview is to be dropped, or `None` while it is to be kept: there is
/// none, the window is on screen (`hidden_since` is `None`), or the page is
/// `busy` with edits it has not saved.
pub fn release_at(has_webview: bool, hidden_since: Option<Instant>, busy: bool) -> Option<Instant> {
    hidden_since.filter(|_| has_webview && !busy).map(|since| since + RELEASE_AFTER)
}

/// Backend index of the right ear, output A (wired headphone).
pub const IDX_RIGHT: usize = 0;
/// Backend index of the left ear, output B (Bluetooth hearing aid).
pub const IDX_LEFT: usize = 1;

/// One message from the UI (`window.ipc.postMessage`), parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// The page finished loading; answer with a state push.
    Ready,
    /// The page holds unsaved edits (`true`, its setup screen is open) or not.
    Busy(bool),
    /// The page wants the list of output devices (`true`), now and whenever it
    /// changes, or no longer wants it (`false`).
    Devices(bool),
    /// The edited profile list; `None` when the message was invalid (it changes
    /// nothing, but the page still gets a state push as the answer).
    ProfileSave(Option<ProfileSave>),
    /// Delay in ms, already clamped.
    Offset(i32),
    /// Volume in percent, already clamped, for the output with backend index `idx`
    /// ([`IDX_LEFT`] = hearing aid, [`IDX_RIGHT`] = wired).
    Vol { idx: usize, percent: i32 },
    Stereo(bool),
    Power(bool),
    Tick(bool),
    Lock(bool),
    /// The settings screen: start with Windows, manage the Windows default
    /// output, low latency for LE Audio.
    Autostart(bool),
    ManageDefault(bool),
    LeLowLatency(bool),
    LipSyncBridge(bool),
    TrayLive(bool),
    TrayNotes(bool),
    Language(Language),
    /// The settings screen: the full name of the output Windows plays into.
    Source(String),
    WinDrag,
    WinClose,
    /// The closing animation is over: the window can go.
    WinGone,
    /// The card by the tray has gone, or was clicked.
    NoteDone,
    NoteOpen,
    /// The "still one tick?" check on the card.
    NoteCheck(CheckStep),
    /// Put the problem report on the clipboard.
    Report,
    /// Open the page where a problem is reported.
    ReportOpen,
}

/// What the check on the card asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStep {
    Start,
    /// One tick was heard.
    Confirm,
    /// Over without an answer.
    End,
}

fn parse_flag(v: &str) -> Option<bool> {
    match v {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// An integer that is clamped into `i32` instead of rejected when it is huge.
fn parse_int(v: &str) -> Option<i32> {
    let n: i64 = v.parse().ok()?;
    Some(n.clamp(i32::MIN as i64, i32::MAX as i64) as i32)
}

/// Parses the UI's plain-string messages (`offset:120`, `vol:L:80`, `power:1`,
/// `win:close`, ...). Anything malformed (unknown word, missing or extra field,
/// non-numeric value, flag other than 0/1) gives `None`; numbers are clamped.
/// `profile:save:<json>` is the exception: the JSON holds ':' itself and is
/// kept whole, and a bad one is still a command (see [`Command::ProfileSave`]).
pub fn parse_command(msg: &str) -> Option<Command> {
    if let Some(json) = msg.strip_prefix("profile:save:") {
        return Some(Command::ProfileSave(parse_profile_save(json)));
    }
    // A device name may hold ':' as well.
    if let Some(name) = msg.strip_prefix("source:") {
        let name = name.trim();
        return (!name.is_empty() && !name.contains(['\r', '\n'])).then(|| Command::Source(name.to_string()));
    }
    let parts: Vec<&str> = msg.split(':').collect();
    match parts.as_slice() {
        ["ready"] => Some(Command::Ready),
        ["devices"] => Some(Command::Devices(true)),
        ["devices", "off"] => Some(Command::Devices(false)),
        ["busy", v] => Some(Command::Busy(parse_flag(v)?)),
        ["offset", v] => Some(Command::Offset(clamp_offset(parse_int(v)?))),
        ["vol", "L", v] => Some(Command::Vol { idx: IDX_LEFT, percent: clamp_vol(parse_int(v)?) }),
        ["vol", "R", v] => Some(Command::Vol { idx: IDX_RIGHT, percent: clamp_vol(parse_int(v)?) }),
        ["stereo", v] => Some(Command::Stereo(parse_flag(v)?)),
        ["power", v] => Some(Command::Power(parse_flag(v)?)),
        ["tick", v] => Some(Command::Tick(parse_flag(v)?)),
        ["lock", v] => Some(Command::Lock(parse_flag(v)?)),
        ["set", "autostart", v] => Some(Command::Autostart(parse_flag(v)?)),
        ["set", "output", v] => Some(Command::ManageDefault(parse_flag(v)?)),
        ["set", "lowlat", v] => Some(Command::LeLowLatency(parse_flag(v)?)),
        ["set", "bridge", v] => Some(Command::LipSyncBridge(parse_flag(v)?)),
        ["set", "live", v] => Some(Command::TrayLive(parse_flag(v)?)),
        ["set", "language", v] => Some(Command::Language(Language::from_code(v)?)),
        ["set", "notes", v] => Some(Command::TrayNotes(parse_flag(v)?)),
        ["win", "drag"] => Some(Command::WinDrag),
        ["win", "close"] => Some(Command::WinClose),
        ["win", "gone"] => Some(Command::WinGone),
        ["note", "done"] => Some(Command::NoteDone),
        ["note", "open"] => Some(Command::NoteOpen),
        ["note", "check", "1"] => Some(Command::NoteCheck(CheckStep::Start)),
        ["note", "check", "ok"] => Some(Command::NoteCheck(CheckStep::Confirm)),
        ["note", "check", "0"] => Some(Command::NoteCheck(CheckStep::End)),
        ["report"] => Some(Command::Report),
        ["report", "open"] => Some(Command::ReportOpen),
        _ => None,
    }
}

/// The UI's word for what one device is doing. An empty needle (no device
/// chosen) is a choice, not a fault; without a status (off, starting,
/// stopping) the device is idle.
fn device_state_word(needle: &str, status: Option<&DeviceStatus>) -> &'static str {
    if needle.trim().is_empty() {
        return "unused";
    }
    match status.map(|d| &d.state) {
        None => "idle",
        Some(DeviceState::Playing) => "playing",
        Some(DeviceState::Missing) => "missing",
        Some(DeviceState::Error(_)) => "error",
    }
}

/// [`device_state_word`] for an ear. With no source chosen nothing plays, so
/// an ear waiting for it is idle, not at fault.
fn ear_state_word(src: &str, needle: &str, status: Option<&DeviceStatus>) -> &'static str {
    match device_state_word(needle, status) {
        "error" if src.trim().is_empty() => "idle",
        word => word,
    }
}

/// The Bluetooth link a playing output uses, `None` for anything else.
pub fn bt_link(d: &DeviceStatus) -> Option<Link> {
    match (&d.state, d.transport) {
        (DeviceState::Playing, Some(Transport::Classic)) => Some(Link::Classic),
        (DeviceState::Playing, Some(Transport::LeAudio)) => Some(Link::Le),
        _ => None,
    }
}

/// What the log says about source, left ear and right ear; a line is written
/// when one of them reads differently than before.
pub fn device_lines(settings: &Settings, status: Option<&Status>) -> [String; 3] {
    let line = |what: &str, needle: &str, d: Option<&DeviceStatus>| {
        let state = match d.map(|d| &d.state) {
            Some(DeviceState::Error(e)) if !needle.trim().is_empty() => format!("error: {e}"),
            _ => device_state_word(needle, d).to_string(),
        };
        match d.and_then(|d| d.name.as_deref()) {
            Some(name) => format!("{what}: {state} ({name})"),
            None => format!("{what}: {state}"),
        }
    };
    [
        line("source", &settings.src, status.map(|s| &s.sink)),
        line("left", &settings.b, status.map(|s| &s.b)),
        line("right", &settings.a, status.map(|s| &s.a)),
    ]
}

/// The source to take after a profile save: one is wanted when no listed
/// output is the chosen one (none chosen, or gone).
pub fn source_after_save(
    settings: &Settings,
    devices: &[String],
    transports: &[(String, Transport)],
    paired: &[PairedDevice],
) -> Option<String> {
    if devices.iter().any(|d| duoear::session::name_matches(d, &settings.src)) {
        return None;
    }
    let mut ears = vec![settings.a.as_str(), settings.b.as_str()];
    ears.extend(settings.profiles.iter().flat_map(|p| [p.left.as_str(), p.right.as_str()]));
    pick_source(devices, transports, paired, &ears).map(String::from)
}

/// Lower case with Turkish `I`/`İ` handling (`I` -> `ı`, `İ` -> `i`).
fn lower_tr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'I' => out.push('ı'),
            'İ' => out.push('i'),
            c => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Description words that say nothing about which device it is.
const GENERIC_WORDS: [&str; 9] =
    ["kulaklık", "kulaklıklar", "hoparlör", "hoparlörler", "headphones", "headphone", "headset", "speakers", "speaker"];

fn is_generic(description: &str) -> bool {
    GENERIC_WORDS.contains(&lower_tr(description.trim()).as_str())
}

/// A short display name for a device name. Windows names look like
/// `<description> (<device>)`; when the description is a generic word
/// ("Kulaklık", "Speakers", ...) the device part is the better name, else the
/// description is. A name without parentheses is returned trimmed.
pub fn short_label(name: &str) -> String {
    let name = name.trim();
    let Some(open) = name.find('(') else {
        return name.to_string();
    };
    let description = name[..open].trim();
    // The text inside the outer parentheses; nested pairs stay in it.
    let rest = &name[open + 1..];
    let mut depth = 1;
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = i;
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = rest[..end].trim();
    if description.is_empty() || (is_generic(description) && !inner.is_empty()) {
        if inner.is_empty() { name.to_string() } else { inner.to_string() }
    } else {
        description.to_string()
    }
}

fn device_json(needle: &str, status: Option<&DeviceStatus>, state: &'static str) -> Value {
    let name = status.and_then(|d| d.name.as_deref());
    json!({
        "label": short_label(name.unwrap_or(needle)),
        "name": name,
        "state": state,
        "le": status.is_some_and(|d| d.transport == Some(Transport::LeAudio)),
    })
}

/// The device list the UI shows: every output but the one the sink needle selects.
pub fn picker_devices(devices: &[String], src_needle: &str) -> Vec<String> {
    devices.iter().filter(|d| !duoear::session::name_matches(d, src_needle)).cloned().collect()
}

/// One entry of the device list the page receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerDevice {
    pub name: String,
    /// `Some(true)`: Bluetooth with its link up, `Some(false)`: Bluetooth with
    /// its link down, `None`: not a Bluetooth device.
    pub bt: Option<bool>,
    /// Attached over Bluetooth LE Audio.
    pub le: bool,
    pub label: String,
    /// Nobody hears it: setup need not ask before taking it as the source.
    pub quiet: bool,
}

/// The list for `window.duoear.devices`: every output but the sink's, with the
/// Bluetooth link state and the short label. Where the classic link says nothing
/// (see [`uses_classic_link`]) a listed output counts as connected.
pub fn picker_entries(
    devices: &[String],
    paired: &[PairedDevice],
    transports: &[(String, Transport)],
    src_needle: &str,
) -> Vec<PickerDevice> {
    picker_devices(devices, src_needle)
        .into_iter()
        .map(|name| {
            let transport = transport_of(transports, &name);
            let bt = if uses_classic_link(transport) { link_state(&name, paired) } else { Some(true) };
            let quiet = quiet_rank(&name, transport, paired).is_some();
            PickerDevice { bt, le: transport == Some(Transport::LeAudio), label: short_label(&name), name, quiet }
        })
        .collect()
}

/// The JSON text of a device list.
pub fn picker_json(entries: &[PickerDevice]) -> String {
    let list: Vec<Value> = entries.iter().map(|d| json!({ "name": d.name, "bt": d.bt, "le": d.le, "label": d.label, "quiet": d.quiet })).collect();
    Value::Array(list).to_string()
}

/// The new `(a, b)` needles after putting device `name` in the ear with backend
/// index `idx` ([`IDX_RIGHT`] = a, [`IDX_LEFT`] = b). `None` when `name` is the
/// sink's device (its output would feed back into its own input) or when
/// nothing would change. When the other ear already uses `name`, it gets this
/// ear's previous needle (the two ears swap).
pub fn assign_ear(a: &str, b: &str, src: &str, idx: usize, name: &str) -> Option<(String, String)> {
    if same_device(name, src) {
        return None;
    }
    let (mine, other) = if idx == IDX_RIGHT { (a, b) } else { (b, a) };
    let new_other = if same_device(name, other) { mine } else { other };
    let (new_a, new_b) = if idx == IDX_RIGHT { (name, new_other) } else { (new_other, name) };
    if (new_a, new_b) == (a, b) {
        return None;
    }
    Some((new_a.to_string(), new_b.to_string()))
}

/// An ear device of a profile as the page gets it: the full name of the
/// current output device the stored text selects (the matching the session
/// uses), else the stored text itself, `None` when there is none.
fn profile_device(stored: &str, devices: Option<&[String]>) -> Option<String> {
    let stored = stored.trim();
    if stored.is_empty() {
        return None;
    }
    let found = devices.and_then(|list| list.iter().find(|d| duoear::session::name_matches(d, stored)));
    Some(found.map_or_else(|| stored.to_string(), |d| d.clone()))
}

/// The object `window.duoear.state(...)` receives. `left` is output B (the
/// hearing aid, `settings.b`, `vol[1]`, `status.b`), `right` is output A (the
/// wired headphone, `settings.a`, `vol[0]`, `status.a`). `devices` is the
/// current output device list, if it has been read. `offset` is the delay in
/// effect; `leUnset` says it is borrowed from classic Bluetooth because LE Audio
/// plays without a delay of its own yet.
pub fn state_json(settings: &Settings, busy: bool, tick: bool, status: Option<&Status>, devices: Option<&[String]>) -> Value {
    let profiles: Vec<Value> = settings
        .profiles
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "left": profile_device(&p.left, devices),
                "right": profile_device(&p.right, devices),
            })
        })
        .collect();
    let le = status.is_some_and(Status::le_active);
    json!({
        "power": settings.enabled,
        "busy": busy,
        "offset": settings.effective_offset(le),
        "leUnset": le && settings.offset_le_ms.is_none(),
        "volL": settings.vol[IDX_LEFT],
        "volR": settings.vol[IDX_RIGHT],
        "stereo": !settings.mono,
        "tick": tick,
        "locked": settings.locked,
        "left": device_json(&settings.b, status.map(|s| &s.b), ear_state_word(&settings.src, &settings.b, status.map(|s| &s.b))),
        "right": device_json(&settings.a, status.map(|s| &s.a), ear_state_word(&settings.src, &settings.a, status.map(|s| &s.a))),
        "sink": device_json(&settings.src, status.map(|s| &s.sink), device_state_word(&settings.src, status.map(|s| &s.sink))),
        "error": status.and_then(|s| s.default_device_error.clone()),
        "profiles": profiles,
        "profile": settings.active().map(|p| p.id.as_str()),
        "setup": settings.profiles.is_empty(),
    })
}

/// The `settings` part of the state: what the settings screen shows. A switch
/// is `null` where the platform has no such thing. `sources` are the outputs
/// Windows could play into: all but the two in the ears, which would feed back.
/// `recent` holds the delays of the last connections, newest first.
pub fn settings_json(settings: &Settings, autostart: Option<bool>, devices: Option<&[String]>, recent: &[i32]) -> Value {
    let sources: Vec<Value> = devices
        .unwrap_or_default()
        .iter()
        .filter(|d| !same_device(d, &settings.a) && !same_device(d, &settings.b))
        .map(|d| json!({ "name": d, "label": short_label(d), "on": duoear::session::name_matches(d, &settings.src) }))
        .collect();
    json!({
        "autostart": autostart,
        "output": duoear::default_device::SUPPORTED.then_some(settings.manage_default_device),
        "lowlat": cfg!(windows).then_some(settings.le_low_latency),
        "bridge": settings.lip_sync_bridge,
        "live": settings.tray_live,
        "notes": settings.tray_notes,
        "language": settings.language.code(),
        "source": short_label(&settings.src),
        "sources": sources,
        "version": env!("CARGO_PKG_VERSION"),
        "recent": recent,
    })
}

// ---- the card by the tray ----------------------------------------------------

/// What the card watches, taken at each look at the shared state.
#[derive(Debug, Clone, PartialEq)]
pub struct Glance {
    pub on: bool,
    pub tick: bool,
    /// The delay in effect.
    pub offset: i32,
    /// Id and name of the active profile.
    pub profile: Option<(String, String)>,
    /// Per backend index: short device name and what it is doing (the words of
    /// the state object).
    pub ears: [(String, &'static str); 2],
    /// Per backend index: the ear plays over Bluetooth (classic or LE).
    pub bt: [bool; 2],
}

impl Glance {
    pub fn new(settings: &Settings, tick: bool, status: Option<&Status>) -> Self {
        let ear = |needle: &str, d: Option<&DeviceStatus>| {
            (short_label(d.and_then(|d| d.name.as_deref()).unwrap_or(needle)), ear_state_word(&settings.src, needle, d))
        };
        Self {
            on: settings.enabled,
            tick,
            offset: settings.effective_offset(status.is_some_and(Status::le_active)),
            profile: settings.active().map(|p| (p.id.clone(), p.name.clone())),
            ears: [ear(&settings.a, status.map(|s| &s.a)), ear(&settings.b, status.map(|s| &s.b))],
            bt: [status.map(|s| &s.a), status.map(|s| &s.b)].map(|d| d.and_then(bt_link).is_some()),
        }
    }

    /// Takes a tick and delay as already told, so ending a check makes no card
    /// for what happened during it; everything else stays news.
    pub fn settle(&mut self, tick: bool, offset: i32) {
        self.tick = tick;
        self.offset = offset;
    }

    /// Ears whose device should play but does not, as the icon wants them: left, right.
    pub fn lost(&self) -> [bool; 2] {
        [IDX_LEFT, IDX_RIGHT].map(|i| matches!(self.ears[i].1, "missing" | "error"))
    }
}

/// The card for what changed between two looks, as the page gets it, or `None`
/// when nothing worth a card did. The most telling change wins: switching off
/// also stops the tick and the devices, and only says that it is off.
pub fn note(before: &Glance, now: &Glance) -> Option<Value> {
    if before.on != now.on {
        return Some(json!({ "kind": "power", "on": now.on }));
    }
    if before.profile != now.profile {
        let (id, name) = now.profile.as_ref()?;
        // A new name for the same profile is not a change of profile.
        return (before.profile.as_ref().map(|p| &p.0) != Some(id)).then(|| json!({ "kind": "profile", "name": name }));
    }
    for (i, ear) in [(IDX_LEFT, "L"), (IDX_RIGHT, "R")] {
        let ((was_label, was), (label, is)) = (&before.ears[i], &now.ears[i]);
        // Another device in the ear, or the start of a session, is no news.
        let kind = match (*was, *is) {
            _ if was_label != label => continue,
            ("playing", "missing" | "error") => "lost",
            ("missing" | "error", "playing") => "back",
            _ => continue,
        };
        let mut card = json!({ "kind": kind, "ear": ear, "label": label });
        // A Bluetooth ear is back and the other one plays: the delay may
        // differ from last time, so offer to check it.
        if kind == "back" && now.bt[i] && now.ears[1 - i].1 == "playing" {
            card["ask"] = true.into();
        }
        return Some(card);
    }
    if before.tick != now.tick {
        return Some(json!({ "kind": "tick", "on": now.tick }));
    }
    (before.offset != now.offset).then(|| json!({ "kind": "delay", "ms": now.offset }))
}

/// What becomes of `news` while the card may be in a check: the card to show,
/// and whether the check ends. Tick and delay changes are the check itself.
pub fn check_news(checking: bool, news: Option<Value>) -> (Option<Value>, bool) {
    match news {
        Some(n) if checking && matches!(n["kind"].as_str(), Some("tick" | "delay")) => (None, false),
        Some(n) => (Some(n), checking),
        None => (None, false),
    }
}

// ---- profiles ---------------------------------------------------------------

/// One profile of a `profile:save` message, already checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveEntry {
    /// `None`: a new profile.
    pub id: Option<String>,
    /// Trimmed, 1 to [`MAX_PROFILE_NAME`] characters (an empty name was replaced).
    pub name: String,
    /// Trimmed device texts; empty means no device.
    pub left: String,
    pub right: String,
}

/// A `profile:save` message that passed the checks that need nothing but the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSave {
    pub entries: Vec<SaveEntry>,
    /// Index into `entries` of the profile that becomes active.
    pub active: usize,
}

/// A text field of the message: absent or null is empty, a string must have no
/// line break. `None` is an invalid field. The text is trimmed.
fn text_field(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => Some(String::new()),
        Some(Value::String(s)) if !s.contains(['\r', '\n']) => Some(s.trim().to_string()),
        _ => None,
    }
}

/// Parses and validates the JSON of `profile:save`: 1 to [`MAX_PROFILES`]
/// profiles, names of at most [`MAX_PROFILE_NAME`] characters without line
/// breaks (an empty one becomes `Profil n`), device texts without line breaks,
/// left and right of a profile selecting different devices, `active` pointing
/// into the list. `None` when anything is wrong.
pub fn parse_profile_save(json: &str) -> Option<ProfileSave> {
    let v: Value = serde_json::from_str(json).ok()?;
    let list = v.get("profiles")?.as_array()?;
    if list.is_empty() || list.len() > MAX_PROFILES {
        return None;
    }
    let active = usize::try_from(v.get("active")?.as_u64()?).ok().filter(|&a| a < list.len())?;
    let mut entries = Vec::with_capacity(list.len());
    for (i, item) in list.iter().enumerate() {
        let id = match item.get("id") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            _ => return None,
        };
        let mut name = text_field(item.get("name"))?;
        if name.chars().count() > MAX_PROFILE_NAME {
            return None;
        }
        if name.is_empty() {
            name = default_profile_name(i + 1);
        }
        let left = text_field(item.get("left"))?;
        let right = text_field(item.get("right"))?;
        if same_device(&left, &right) {
            return None;
        }
        entries.push(SaveEntry { id, name, left, right });
    }
    Some(ProfileSave { entries, active })
}

/// The id `n` that is not in use: `p<max+1>` over the ids of the form `p<n>`.
fn fresh_id(taken: &[&str]) -> String {
    let max = taken.iter().filter_map(|id| id.strip_prefix('p')?.parse::<u32>().ok()).max().unwrap_or(0);
    format!("p{}", max.saturating_add(1))
}

/// Applies a save message to the stored profile list. An entry with a known id
/// keeps that profile's delay, volumes and channel mode and takes the new name
/// and devices; any other entry is a new profile (new id, default calibration);
/// stored profiles missing from the message are gone. Returns the new list and
/// the id of the profile to activate. `None` (nothing to change) when an ear
/// is the sink's device (`src` is its name needle) or one id appears twice.
pub fn apply_profile_save(stored: &[Profile], src: &str, save: &ProfileSave) -> Option<(Vec<Profile>, String)> {
    if save.entries.iter().any(|e| same_device(&e.left, src) || same_device(&e.right, src)) {
        return None;
    }
    let mut seen: Vec<&str> = Vec::new();
    for id in save.entries.iter().filter_map(|e| e.id.as_deref()) {
        if seen.contains(&id) {
            return None;
        }
        seen.push(id);
    }
    // New ids are numbered past every id in use, deleted ones included.
    let mut taken: Vec<String> = stored.iter().map(|p| p.id.clone()).collect();
    let mut out = Vec::with_capacity(save.entries.len());
    for e in &save.entries {
        let mut p = match e.id.as_deref().and_then(|id| stored.iter().find(|p| p.id == id)) {
            Some(old) => old.clone(),
            None => {
                let id = fresh_id(&taken.iter().map(String::as_str).collect::<Vec<_>>());
                taken.push(id.clone());
                Profile::new(&id, "", "", "")
            }
        };
        p.name = e.name.clone();
        p.left = e.left.clone();
        p.right = e.right.clone();
        out.push(p);
    }
    let active = out[save.active].id.clone();
    Some((out, active))
}

/// A name as a menu shows it: a lone `&` would be taken as the mnemonic mark
/// and disappear.
fn menu_text(name: &str) -> String {
    name.replace('&', "&&")
}

/// The check items of the tray's profile submenu from the `(id, name)` pairs:
/// one per profile, the active one checked.
pub fn profile_entries(profiles: &[(String, String)], active: Option<&str>) -> Vec<DeviceEntry> {
    profiles
        .iter()
        .map(|(id, name)| DeviceEntry { label: menu_text(name), id: profile_menu_id(id), checked: active == Some(id.as_str()) })
        .collect()
}

// ---- tray menu ------------------------------------------------------------

/// Menu item ids of the fixed tray entries.
pub const ID_TOGGLE: &str = "toggle";
pub const ID_TICK: &str = "tick";
pub const ID_SHOW: &str = "show";
pub const ID_QUIT: &str = "quit";
pub const ID_REFRESH: &str = "refresh";
pub const ID_AUTOSTART: &str = "autostart";
pub const ID_MANAGE_DEFAULT: &str = "manage_default";
pub const ID_LE_LOW_LATENCY: &str = "le_low_latency";
/// "Kurulum…": show the window and open the setup screen.
pub const ID_SETUP: &str = "setup";
/// Prefix of the profile items: `profile:<profile id>`.
const ID_PROFILE_PREFIX: &str = "profile:";
/// Prefix of the device items: `dev:<role>:<device name>`.
const ID_DEVICE_PREFIX: &str = "dev";

/// Which of the three device settings a tray device item sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Output A, the wired headphone, right ear (`settings.a`).
    Right,
    /// Output B, the Bluetooth hearing aid, left ear (`settings.b`); may be none.
    Left,
    /// The output Windows plays into (`settings.src`).
    Sink,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Right, Role::Left, Role::Sink];

    /// Position in [`Role::ALL`].
    pub fn index(self) -> usize {
        match self {
            Role::Right => 0,
            Role::Left => 1,
            Role::Sink => 2,
        }
    }

    /// Submenu title.
    pub fn title(self) -> &'static str {
        match self {
            Role::Right => t!("Sağ kulak (kablolu)", "Right ear (wired)"),
            Role::Left => t!("Sol kulak (işitme cihazı)", "Left ear (hearing aid)"),
            Role::Sink => t!("Ses kaynağı (yutak)", "Sound source"),
        }
    }

    /// Word used in the menu item id.
    fn tag(self) -> &'static str {
        match self {
            Role::Right => "a",
            Role::Left => "b",
            Role::Sink => "src",
        }
    }

    fn from_tag(tag: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.tag() == tag)
    }
}

/// One check item of a device submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub label: String,
    pub id: String,
    pub checked: bool,
}

/// Menu id of "choose `name` for `role`". The name travels in the id (not an
/// index), so a list that changed since the menu was built cannot pick another device.
pub fn device_id(role: Role, name: &str) -> String {
    format!("{ID_DEVICE_PREFIX}:{}:{name}", role.tag())
}

/// Label of the "no device" choice.
pub fn none_label() -> &'static str {
    t!("(yok)", "(none)")
}

/// The check items for one role's submenu: "(yok)" first when `offer_none`
/// (checked while `needle` is empty), then one item per device, checked when
/// it matches `needle`.
pub fn device_entries(role: Role, devices: &[String], needle: &str, offer_none: bool) -> Vec<DeviceEntry> {
    let mut entries = Vec::with_capacity(devices.len() + 1);
    if offer_none {
        entries.push(DeviceEntry {
            label: none_label().to_string(),
            id: device_id(role, ""),
            checked: needle.trim().is_empty(),
        });
    }
    entries.extend(devices.iter().map(|name| DeviceEntry {
        label: menu_text(name),
        id: device_id(role, name),
        checked: duoear::session::name_matches(name, needle),
    }));
    entries
}

/// Menu id of "activate the profile `id`".
pub fn profile_menu_id(id: &str) -> String {
    format!("{ID_PROFILE_PREFIX}{id}")
}

/// What a tray menu click asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    Toggle,
    Tick,
    Show,
    Quit,
    RefreshDevices,
    ToggleAutostart,
    ToggleManageDefault,
    ToggleLeLowLatency,
    /// Show the window and open the setup screen.
    Setup,
    /// Activate the profile with this id.
    Profile(String),
    /// Use `name` (the full device name) for `role`; an empty name (only
    /// valid for [`Role::Left`]) means "none".
    Device { role: Role, name: String },
}

/// Parses a tray menu item id. Unknown ids, unknown roles and an empty device
/// name for a role that needs a device give `None`.
pub fn parse_menu_id(id: &str) -> Option<MenuAction> {
    match id {
        ID_TOGGLE => return Some(MenuAction::Toggle),
        ID_TICK => return Some(MenuAction::Tick),
        ID_SHOW => return Some(MenuAction::Show),
        ID_QUIT => return Some(MenuAction::Quit),
        ID_REFRESH => return Some(MenuAction::RefreshDevices),
        ID_AUTOSTART => return Some(MenuAction::ToggleAutostart),
        ID_MANAGE_DEFAULT => return Some(MenuAction::ToggleManageDefault),
        ID_LE_LOW_LATENCY => return Some(MenuAction::ToggleLeLowLatency),
        ID_SETUP => return Some(MenuAction::Setup),
        _ => {}
    }
    if let Some(profile) = id.strip_prefix(ID_PROFILE_PREFIX) {
        return (!profile.is_empty()).then(|| MenuAction::Profile(profile.to_string()));
    }
    // Device names can contain ':', so only the first two separators count.
    let mut parts = id.splitn(3, ':');
    if parts.next()? != ID_DEVICE_PREFIX {
        return None;
    }
    let role = Role::from_tag(parts.next()?)?;
    let name = parts.next()?;
    if name.is_empty() && role != Role::Left {
        return None;
    }
    Some(MenuAction::Device { role, name: name.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(needle: &str, state: DeviceState) -> DeviceStatus {
        DeviceStatus { needle: needle.into(), name: None, state, transport: None, game_stream: None }
    }

    /// Settings with distinct values everywhere, so a swapped index shows up.
    fn settings() -> Settings {
        Settings {
            offset_ms: 120,
            mono: false,
            vol: [80, 130],
            src: "Sink".into(),
            a: "Wired".into(),
            b: "Aid".into(),
            enabled: true,
            locked: true,
            ..Settings::default()
        }
    }

    fn session_status(sink: DeviceStatus, a: DeviceStatus, b: DeviceStatus) -> Status {
        Status { sink, a, b, default_device_managed: false, default_device_error: None }
    }

    #[test]
    fn offset_is_clamped_to_the_gui_range() {
        assert_eq!(clamp_offset(-900), -500);
        assert_eq!(clamp_offset(-500), -500);
        assert_eq!(clamp_offset(-120), -120, "either ear may be the slow one");
        assert_eq!(clamp_offset(900), 500);
        assert_eq!(clamp_offset(180), 180);
        assert_eq!(step_offset(498, 5), 500);
        assert_eq!(step_offset(-498, -5), -500);
        assert_eq!(step_offset(i32::MIN, -5), -500, "no overflow");
        assert_eq!(step_offset(i32::MAX, 5), 500, "no overflow");
        assert_eq!(step_offset(180, -1), 179);
    }

    #[test]
    fn volume_is_clamped_to_0_200() {
        assert_eq!((clamp_vol(-3), clamp_vol(250), clamp_vol(80)), (0, 200, 80));
    }

    #[test]
    fn tooltip_and_offset_text() {
        assert_eq!(tooltip(true, 180), "DuoEar: açık, 180 ms");
        assert_eq!(tooltip(true, -20), "DuoEar: açık, -20 ms");
        assert_eq!(tooltip(false, 180), "DuoEar: kapalı");
    }

    fn area(left: i32, top: i32, right: i32, bottom: i32) -> Area {
        Area { left, top, right, bottom }
    }

    #[test]
    fn window_goes_to_the_bottom_right_of_the_work_area_wherever_the_taskbar_is() {
        // 1920x1080 with a 48 px taskbar at the bottom, left, right and top.
        assert_eq!(corner_position(area(0, 0, 1920, 1032), 420, 716, 12), (1488, 304));
        assert_eq!(corner_position(area(48, 0, 1920, 1080), 420, 716, 12), (1488, 352));
        assert_eq!(corner_position(area(0, 0, 1872, 1080), 420, 716, 12), (1440, 352));
        assert_eq!(corner_position(area(0, 48, 1920, 1080), 420, 716, 12), (1488, 352));
    }

    #[test]
    fn window_placement_handles_monitors_at_negative_coordinates() {
        assert_eq!(corner_position(area(-1920, -200, 0, 832), 420, 716, 12), (-432, 104));
        assert_eq!(corner_position(area(-2560, -1440, -640, -408), 420, 716, 12), (-1072, -1136));
    }

    #[test]
    fn window_placement_works_in_physical_px_of_a_scaled_monitor() {
        // 150 %: the 420x716 window and its 12 px margin arrive scaled.
        assert_eq!(corner_position(area(0, 0, 2560, 1368), 630, 1074, 18), (1912, 276));
    }

    #[test]
    fn a_window_too_large_for_the_work_area_keeps_to_its_top_left() {
        // Taller than 1080p at 150 %.
        assert_eq!(corner_position(area(0, 0, 1920, 1008), 630, 1074, 18), (1272, 0));
        // Fits, but not with the margin.
        assert_eq!(corner_position(area(0, 40, 1920, 760), 420, 716, 12), (1488, 40));
        assert_eq!(corner_position(area(-800, -600, -400, -200), 420, 716, 12), (-800, -600));
    }

    #[test]
    fn commands_parse() {
        assert_eq!(parse_command("ready"), Some(Command::Ready));
        assert_eq!(parse_command("offset:120"), Some(Command::Offset(120)));
        assert_eq!(parse_command("offset:-35"), Some(Command::Offset(-35)));
        assert_eq!(parse_command("stereo:1"), Some(Command::Stereo(true)));
        assert_eq!(parse_command("stereo:0"), Some(Command::Stereo(false)));
        assert_eq!(parse_command("power:1"), Some(Command::Power(true)));
        assert_eq!(parse_command("tick:0"), Some(Command::Tick(false)));
        assert_eq!(parse_command("lock:1"), Some(Command::Lock(true)));
        assert_eq!(parse_command("win:drag"), Some(Command::WinDrag));
        assert_eq!(parse_command("win:close"), Some(Command::WinClose));
        assert_eq!(parse_command("devices"), Some(Command::Devices(true)));
        assert_eq!(parse_command("devices:off"), Some(Command::Devices(false)));
    }

    #[test]
    fn an_ampersand_in_a_name_shows_in_the_menu() {
        let profiles = [("p1".to_string(), "Ev & İş".to_string())];
        assert_eq!(profile_entries(&profiles, None)[0].label, "Ev && İş");
        let devices = ["Speakers (B&O)".to_string()];
        let entry = &device_entries(Role::Right, &devices, "B&O", false)[0];
        assert_eq!((entry.label.as_str(), entry.checked), ("Speakers (B&&O)", true));
        assert_eq!(entry.id, "dev:a:Speakers (B&O)", "the id keeps the real name");
    }

    #[test]
    fn busy_parses() {
        assert_eq!(parse_command("busy:1"), Some(Command::Busy(true)));
        assert_eq!(parse_command("busy:0"), Some(Command::Busy(false)));
        for bad in ["busy", "busy:", "busy:2", "busy:1:0"] {
            assert_eq!(parse_command(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_webview_goes_only_after_a_while_hidden_and_never_with_unsaved_edits() {
        let hidden = Instant::now();
        assert_eq!(release_at(true, Some(hidden), false), Some(hidden + RELEASE_AFTER));
        assert_eq!(release_at(false, Some(hidden), false), None, "nothing to drop");
        assert_eq!(release_at(true, None, false), None, "on screen");
        assert_eq!(release_at(true, Some(hidden), true), None, "the setup screen is open");
    }

    #[test]
    fn the_old_device_commands_are_gone() {
        for old in ["dev:L:Phonak", "dev:R:Kulaklık (EarPods)", "dev:L:", "dev:X:Name"] {
            assert_eq!(parse_command(old), None, "{old:?}");
        }
        for bad in ["devices:on", "devices:", "devices:off:1", "devices:1", "devices "] {
            assert_eq!(parse_command(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn left_is_the_hearing_aid_and_right_is_the_wired_output() {
        // Left ear = output B = backend index 1; right ear = output A = index 0.
        assert_eq!(parse_command("vol:L:80"), Some(Command::Vol { idx: 1, percent: 80 }));
        assert_eq!(parse_command("vol:R:90"), Some(Command::Vol { idx: 0, percent: 90 }));
    }

    #[test]
    fn command_numbers_are_clamped() {
        assert_eq!(parse_command("offset:9999"), Some(Command::Offset(500)));
        assert_eq!(parse_command("offset:-9999"), Some(Command::Offset(-500)));
        assert_eq!(parse_command("offset:99999999999999"), Some(Command::Offset(500)));
        assert_eq!(parse_command("vol:L:250"), Some(Command::Vol { idx: 1, percent: 200 }));
        assert_eq!(parse_command("vol:R:-4"), Some(Command::Vol { idx: 0, percent: 0 }));
    }

    #[test]
    fn the_page_gets_the_delay_in_effect_and_a_hint_while_le_has_none() {
        let mut b = status("Aid", DeviceState::Playing);
        b.transport = Some(Transport::LeAudio);
        let mut st = Status {
            sink: status("Sink", DeviceState::Playing),
            a: status("Wired", DeviceState::Playing),
            b,
            default_device_managed: false,
            default_device_error: None,
        };
        let mut s = Settings { offset_ms: 180, ..settings() };
        let v = state_json(&s, false, false, Some(&st), None);
        assert_eq!((&v["offset"], &v["leUnset"], &v["left"]["le"]), (&json!(180), &json!(true), &json!(true)));
        s.set_offset(40, true);
        let v = state_json(&s, false, false, Some(&st), None);
        assert_eq!((&v["offset"], &v["leUnset"]), (&json!(40), &json!(false)));
        // Back on classic Bluetooth, or not playing: the classic delay again.
        st.b.transport = Some(Transport::Classic);
        let v = state_json(&s, false, false, Some(&st), None);
        assert_eq!((&v["offset"], &v["leUnset"], &v["left"]["le"]), (&json!(180), &json!(false), &json!(false)));
        st.b = DeviceStatus { transport: Some(Transport::LeAudio), ..status("Aid", DeviceState::Missing) };
        assert_eq!(state_json(&s, false, false, Some(&st), None)["offset"], json!(180));
    }

    #[test]
    fn an_le_audio_output_is_listed_as_connected_whatever_the_classic_link_says() {
        let name = "Kulaklık (Aid)".to_string();
        let paired = [PairedDevice { name: "Aid".into(), connected: false }];
        let list = |t: &[(String, Transport)]| picker_entries(std::slice::from_ref(&name), &paired, t, "Sink");
        let le = &list(&[(name.clone(), Transport::LeAudio)])[0];
        assert_eq!((le.bt, le.le), (Some(true), true));
        let classic = &list(&[(name.clone(), Transport::Classic)])[0];
        assert_eq!((classic.bt, classic.le), (Some(false), false));
        assert_eq!(list(&[])[0].bt, Some(false));
    }

    #[test]
    fn settings_screen_commands_parse() {
        assert_eq!(parse_command("set:autostart:1"), Some(Command::Autostart(true)));
        assert_eq!(parse_command("set:output:0"), Some(Command::ManageDefault(false)));
        assert_eq!(parse_command("set:lowlat:1"), Some(Command::LeLowLatency(true)));
        assert_eq!(parse_command("set:live:0"), Some(Command::TrayLive(false)));
        assert_eq!(parse_command("set:notes:1"), Some(Command::TrayNotes(true)));
        assert_eq!(parse_command("set:language:en"), Some(Command::Language(Language::English)));
        assert_eq!(parse_command("set:language:de"), None);
        assert_eq!(parse_command("win:gone"), Some(Command::WinGone));
        assert_eq!((parse_command("note:done"), parse_command("note:open")), (Some(Command::NoteDone), Some(Command::NoteOpen)));
        assert_eq!(parse_command("source:Hoparlör (A: B)"), Some(Command::Source("Hoparlör (A: B)".into())));
        for bad in ["set", "set:autostart", "set:autostart:2", "set:other:1", "source", "source:", "source:  ", "source:a\nb"] {
            assert_eq!(parse_command(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_settings_screen_offers_every_output_but_the_ears() {
        let devices: Vec<String> =
            ["Kulaklık (EarPods)", "Kulaklıklar (Aid)", "Realtek Digital Output (Realtek(R) Audio)", "Hoparlör (USB)"].map(String::from).into();
        let s = Settings { a: "EarPods".into(), b: "Aid".into(), src: "Realtek Digital Output".into(), ..Settings::default() };
        let v = settings_json(&s, Some(true), Some(&devices), &[185, 190]);
        assert_eq!(v["recent"], json!([185, 190]));
        let list: Vec<_> = v["sources"].as_array().unwrap().iter().map(|d| (d["label"].as_str().unwrap(), d["on"].as_bool().unwrap())).collect();
        assert_eq!(list, [("Realtek Digital Output", true), ("USB", false)]);
        assert_eq!((&v["autostart"], &v["source"]), (&json!(true), &json!("Realtek Digital Output")));
        // No ear chosen hides nothing, no list yet is an empty list, no autostart on this platform is null.
        let v = settings_json(&Settings { a: String::new(), b: String::new(), ..s }, None, Some(&devices), &[]);
        assert_eq!((v["sources"].as_array().unwrap().len(), &v["autostart"]), (4, &Value::Null));
        assert_eq!(settings_json(&Settings::default(), None, None, &[])["sources"], json!([]));
    }

    fn glance() -> Glance {
        Glance {
            on: true,
            tick: false,
            offset: 180,
            profile: Some(("p1".into(), "Ev".into())),
            ears: [("EarPods".into(), "playing"), ("Aid".into(), "playing")],
            bt: [false, false],
        }
    }

    #[test]
    fn a_card_tells_what_changed() {
        let a = glance();
        assert_eq!(note(&a, &a), None);
        assert_eq!(note(&a, &Glance { offset: 181, ..a.clone() }), Some(json!({ "kind": "delay", "ms": 181 })));
        assert_eq!(note(&a, &Glance { tick: true, ..a.clone() }), Some(json!({ "kind": "tick", "on": true })));
        let other = Glance { profile: Some(("p2".into(), "Salon".into())), offset: 40, ..a.clone() };
        assert_eq!(note(&a, &other), Some(json!({ "kind": "profile", "name": "Salon" })), "its delay comes along silently");
        let renamed = Glance { profile: Some(("p1".into(), "Oda".into())), ..a.clone() };
        assert_eq!(note(&a, &renamed), None);
        let gone = Glance { ears: [a.ears[0].clone(), ("Aid".into(), "missing")], ..a.clone() };
        assert_eq!(note(&a, &gone), Some(json!({ "kind": "lost", "ear": "L", "label": "Aid" })));
        assert_eq!(note(&gone, &a), Some(json!({ "kind": "back", "ear": "L", "label": "Aid" })));
        assert_eq!((a.lost(), gone.lost()), ([false, false], [true, false]));
    }

    #[test]
    fn starting_stopping_and_swapping_devices_make_no_device_cards() {
        let a = glance();
        let idle = [("EarPods".to_string(), "idle"), ("Aid".to_string(), "idle")];
        let off = Glance { on: false, ears: idle.clone(), ..a.clone() };
        assert_eq!(note(&a, &off), Some(json!({ "kind": "power", "on": false })));
        assert_eq!(note(&Glance { ears: idle.clone(), ..a.clone() }, &a), None, "the session has just started");
        let missing = Glance { ears: [a.ears[0].clone(), ("Aid".into(), "missing")], ..a.clone() };
        assert_eq!(note(&Glance { ears: idle, ..a.clone() }, &missing), None);
        let swapped = Glance { ears: [a.ears[0].clone(), ("JBL".into(), "missing")], ..a.clone() };
        assert_eq!(note(&a, &swapped), None);
    }

    #[test]
    fn malformed_commands_are_rejected() {
        for bad in [
            "", "nope", "offset", "offset:", "offset:abc", "offset:1.5", "offset: 5", "offset:5:6", "vol:L", "vol:X:5",
            "vol:L:x", "vol::5", "stereo:2", "stereo:", "power:yes", "tick:-1", "lock:true", "win", "win:resize", "win:min",
            "ready:1", "READY",
        ] {
            assert_eq!(parse_command(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn state_maps_settings_to_the_right_fields() {
        let v = state_json(&settings(), false, true, None, None);
        assert_eq!(v["power"], true);
        assert_eq!(v["busy"], false);
        assert_eq!(v["offset"], 120);
        assert_eq!(v["stereo"], true, "stereo is the opposite of mono");
        assert_eq!(v["tick"], true);
        assert_eq!(v["locked"], true);
        assert_eq!(v["error"], Value::Null);
        // Left = output B (hearing aid): settings.b and vol[1]. Right = output A (wired): settings.a and vol[0].
        assert_eq!(v["volL"], 130);
        assert_eq!(v["volR"], 80);
        assert_eq!(v["left"]["label"], "Aid");
        assert_eq!(v["right"]["label"], "Wired");
        assert_eq!(v["sink"]["label"], "Sink");

        let mono = state_json(&Settings { mono: true, enabled: false, ..settings() }, true, false, None, None);
        assert_eq!((mono["stereo"].clone(), mono["power"].clone(), mono["busy"].clone()), (false.into(), false.into(), true.into()));
    }

    #[test]
    fn state_carries_resolved_names_and_short_labels() {
        let st = Status {
            a: DeviceStatus { needle: "Wired".into(), name: Some("Kulaklık (EarPods)".into()), state: DeviceState::Playing, transport: None, game_stream: None },
            b: DeviceStatus { needle: "Aid".into(), name: None, state: DeviceState::Missing, transport: None, game_stream: None },
            ..session_status(
                DeviceStatus { needle: "Sink".into(), name: Some("VG27AQE5A (NVIDIA High Definition Audio)".into()), state: DeviceState::Playing, transport: None, game_stream: None },
                status("", DeviceState::Missing),
                status("", DeviceState::Missing),
            )
        };
        let v = state_json(&settings(), false, false, Some(&st), None);
        assert_eq!(v["right"]["name"], "Kulaklık (EarPods)");
        assert_eq!(v["right"]["label"], "EarPods");
        assert_eq!(v["sink"]["name"], "VG27AQE5A (NVIDIA High Definition Audio)");
        assert_eq!(v["sink"]["label"], "VG27AQE5A");
        // Unresolved: no name, the needle is what there is to show.
        assert_eq!(v["left"]["name"], Value::Null);
        assert_eq!(v["left"]["label"], "Aid");
        // No status at all (off): names are null, labels come from the needles.
        let off = state_json(&settings(), false, false, None, None);
        assert_eq!((off["right"]["name"].clone(), off["right"]["label"].clone()), (Value::Null, "Wired".into()));
    }

    #[test]
    fn short_labels() {
        for (name, want) in [
            ("Kulaklık (EarPods)", "EarPods"),
            ("Kulaklıklar (L-Phonak işitme cihazı)", "L-Phonak işitme cihazı"),
            ("VG27AQE5A (NVIDIA High Definition Audio)", "VG27AQE5A"),
            ("Hoparlör (Steam Streaming Speakers)", "Steam Streaming Speakers"),
            ("Realtek Digital Output (Realtek(R) Audio)", "Realtek Digital Output"),
            ("Headphones (Realtek(R) Audio)", "Realtek(R) Audio"),
            ("KULAKLIK (X)", "X"),
            ("HOPARLÖRLER (X)", "X"),
            ("Speakers (USB DAC)", "USB DAC"),
            ("Headset (Foo)", "Foo"),
            ("Phonak", "Phonak"),
            ("  Phonak  ", "Phonak"),
            ("Kulaklık", "Kulaklık"),
            ("", ""),
        ] {
            assert_eq!(short_label(name), want, "{name:?}");
        }
        // Nothing useful inside the parentheses: keep what there is.
        assert_eq!(short_label("Kulaklık ()"), "Kulaklık");
        assert_eq!(short_label("Kulaklık (EarPods"), "EarPods", "unbalanced");
        assert_eq!(short_label("(Foo)"), "Foo");
    }

    #[test]
    fn picker_list_hides_the_sink_device() {
        let devices = names(&["Kulaklık (EarPods)", "Hoparlör (Steam Streaming Speakers)", "Phonak"]);
        assert_eq!(picker_devices(&devices, "Steam Streaming"), names(&["Kulaklık (EarPods)", "Phonak"]));
        assert_eq!(picker_devices(&devices, ""), devices, "no sink chosen: nothing hidden");
        assert_eq!(picker_devices(&devices, "Yok böyle"), devices);
        assert!(picker_devices(&[], "x").is_empty());
    }

    #[test]
    fn assigning_a_device_to_an_ear() {
        let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        // Plain: a free device goes in the ear, the other ear stays.
        assert_eq!(assign_ear("Wired", "Aid", "Sink", IDX_RIGHT, "Kulaklık (EarPods)"), pair("Kulaklık (EarPods)", "Aid"));
        assert_eq!(assign_ear("Wired", "Aid", "Sink", IDX_LEFT, "Kulaklık (EarPods)"), pair("Wired", "Kulaklık (EarPods)"));
        // An empty ear takes a device without touching the other one.
        assert_eq!(assign_ear("Wired", "", "Sink", IDX_LEFT, "Phonak"), pair("Wired", "Phonak"));
    }

    #[test]
    fn assigning_the_other_ears_device_swaps_the_ears() {
        let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        // The needle selects the device by substring, a full name is enough too.
        assert_eq!(assign_ear("Wired", "Aid", "Sink", IDX_RIGHT, "Kulaklıklar (Aid X)"), pair("Kulaklıklar (Aid X)", "Wired"));
        assert_eq!(assign_ear("Wired", "Aid", "Sink", IDX_LEFT, "Kulaklık (Wired)"), pair("Aid", "Kulaklık (Wired)"));
        // The ear that gives up its device may have been empty: the other ear is then left empty.
        assert_eq!(assign_ear("", "Aid", "Sink", IDX_RIGHT, "Phonak Aid"), pair("Phonak Aid", ""));
    }

    #[test]
    fn the_sink_device_is_refused() {
        assert_eq!(assign_ear("Wired", "Aid", "Steam", IDX_RIGHT, "Hoparlör (Steam Streaming Speakers)"), None);
        assert_eq!(assign_ear("Wired", "Aid", "steam", IDX_LEFT, "Hoparlör (Steam Streaming Speakers)"), None);
        // Symmetric: a shorter needle that selects a full sink name is refused too.
        assert_eq!(assign_ear("Wired", "Aid", "Realtek Digital Output (Realtek(R) Audio)", IDX_RIGHT, "Realtek Digital Output"), None);
        // No sink chosen: nothing is refused.
        assert!(assign_ear("Wired", "Aid", "", IDX_LEFT, "Hoparlör (Steam Streaming Speakers)").is_some());
    }

    #[test]
    fn assigning_what_is_already_there_changes_nothing() {
        assert_eq!(assign_ear("Kulaklık (EarPods)", "Aid", "Sink", IDX_RIGHT, "Kulaklık (EarPods)"), None);
        assert_eq!(assign_ear("Wired", "Phonak", "Sink", IDX_LEFT, "Phonak"), None);
        // A needle that only selects the device is made exact, which is a change.
        assert_eq!(
            assign_ear("earpods", "Aid", "Sink", IDX_RIGHT, "Kulaklık (EarPods)"),
            Some(("Kulaklık (EarPods)".to_string(), "Aid".to_string()))
        );
    }

    #[test]
    fn state_takes_each_device_state_from_its_own_status() {
        // Different state per slot, so left and right cannot be swapped unnoticed.
        let st = session_status(
            status("Sink", DeviceState::Error("x".into())),
            status("Wired", DeviceState::Playing),
            status("Aid", DeviceState::Missing),
        );
        let v = state_json(&settings(), false, false, Some(&st), None);
        assert_eq!(v["right"]["state"], "playing", "right = A = status.a");
        assert_eq!(v["left"]["state"], "missing", "left = B = status.b");
        assert_eq!(v["sink"]["state"], "error");

        let swapped = session_status(
            status("Sink", DeviceState::Playing),
            status("Wired", DeviceState::Missing),
            status("Aid", DeviceState::Playing),
        );
        let v = state_json(&settings(), false, false, Some(&swapped), None);
        assert_eq!((v["right"]["state"].clone(), v["left"]["state"].clone()), ("missing".into(), "playing".into()));
    }

    #[test]
    fn every_device_state_word() {
        let playing = status("N", DeviceState::Playing);
        let missing = status("N", DeviceState::Missing);
        let error = status("N", DeviceState::Error("boom".into()));
        assert_eq!(device_state_word("N", Some(&playing)), "playing");
        assert_eq!(device_state_word("N", Some(&missing)), "missing");
        assert_eq!(device_state_word("N", Some(&error)), "error");
        assert_eq!(device_state_word("N", None), "idle", "off, starting or stopping");
        // An empty needle wins over everything: the slot is not used.
        assert_eq!(device_state_word("", None), "unused");
        assert_eq!(device_state_word("  ", Some(&playing)), "unused");
        assert_eq!(device_state_word("", Some(&missing)), "unused");
    }

    #[test]
    fn unused_hearing_aid_and_default_device_error_reach_the_ui() {
        let st = Status {
            default_device_error: Some("erişim reddedildi".into()),
            ..session_status(
                status("Sink", DeviceState::Playing),
                status("Wired", DeviceState::Playing),
                status("", DeviceState::Missing),
            )
        };
        let v = state_json(&Settings { b: String::new(), ..settings() }, false, false, Some(&st), None);
        assert_eq!(v["left"]["state"], "unused");
        assert_eq!(v["left"]["label"], "");
        assert_eq!(v["error"], "erişim reddedildi");
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn device_entries_check_the_matching_device() {
        let devices = names(&["Kulaklık (EarPods)", "Hoparlör (Realtek)", "Phonak işitme cihazı"]);
        let e = device_entries(Role::Right, &devices, "earpods", false);
        assert_eq!(e.len(), 3, "no (yok) for a role that needs a device");
        assert_eq!(e[0], DeviceEntry { label: "Kulaklık (EarPods)".into(), id: "dev:a:Kulaklık (EarPods)".into(), checked: true });
        assert!(!e[1].checked && !e[2].checked);
        assert_eq!(e[2].id, "dev:a:Phonak işitme cihazı");
        // Nothing matches: nothing is checked.
        assert!(device_entries(Role::Sink, &devices, "Yok böyle", false).iter().all(|d| !d.checked));
        // An empty needle never checks a device.
        assert!(device_entries(Role::Right, &devices, "", false).iter().all(|d| !d.checked));
    }

    #[test]
    fn device_entries_offer_none_first_and_check_it_for_an_empty_needle() {
        let devices = names(&["Phonak", "Realtek"]);
        let none = device_entries(Role::Left, &devices, "  ", true);
        assert_eq!(none.len(), 3);
        assert_eq!(none[0], DeviceEntry { label: "(yok)".into(), id: "dev:b:".into(), checked: true });
        assert!(!none[1].checked && !none[2].checked);

        let chosen = device_entries(Role::Left, &devices, "phonak", true);
        assert!(!chosen[0].checked, "(yok) is not checked while a device is chosen");
        assert!(chosen[1].checked && !chosen[2].checked);
        assert_eq!(chosen[1].id, "dev:b:Phonak");
    }

    #[test]
    fn device_entries_of_an_empty_list() {
        assert!(device_entries(Role::Right, &[], "x", false).is_empty());
        assert_eq!(device_entries(Role::Left, &[], "", true).len(), 1);
    }

    #[test]
    fn menu_ids_of_fixed_items_parse() {
        assert_eq!(parse_menu_id("toggle"), Some(MenuAction::Toggle));
        assert_eq!(parse_menu_id("tick"), Some(MenuAction::Tick));
        assert_eq!(parse_menu_id("show"), Some(MenuAction::Show));
        assert_eq!(parse_menu_id("quit"), Some(MenuAction::Quit));
        assert_eq!(parse_menu_id("refresh"), Some(MenuAction::RefreshDevices));
        assert_eq!(parse_menu_id("autostart"), Some(MenuAction::ToggleAutostart));
        assert_eq!(parse_menu_id("manage_default"), Some(MenuAction::ToggleManageDefault));
        assert_eq!(parse_menu_id("le_low_latency"), Some(MenuAction::ToggleLeLowLatency));
        assert_eq!(parse_menu_id("setup"), Some(MenuAction::Setup));
    }

    #[test]
    fn profile_menu_ids_round_trip() {
        for id in ["p1", "p12", "a:b", "x.y"] {
            assert_eq!(parse_menu_id(&profile_menu_id(id)), Some(MenuAction::Profile(id.to_string())), "{id:?}");
        }
        assert_eq!(parse_menu_id("profile:"), None);
        assert_eq!(parse_menu_id("profile"), None);
        assert_eq!(parse_menu_id("profiles:p1"), None);
    }

    #[test]
    fn tray_profile_entries_check_the_active_one() {
        let list = [("p1".to_string(), "EV".to_string()), ("p2".to_string(), "SALON".to_string())];
        let e = profile_entries(&list, Some("p2"));
        assert_eq!(e[0], DeviceEntry { label: "EV".into(), id: "profile:p1".into(), checked: false });
        assert_eq!(e[1], DeviceEntry { label: "SALON".into(), id: "profile:p2".into(), checked: true });
        assert!(profile_entries(&list, None).iter().all(|x| !x.checked));
        assert!(profile_entries(&[], Some("p1")).is_empty());
    }

    #[test]
    fn device_menu_ids_round_trip_even_with_colons_in_the_name() {
        for role in Role::ALL {
            for name in ["Hoparlör (Realtek)", "Headset: Hands-Free AG: x", ":", "a:b:c"] {
                let id = device_id(role, name);
                assert_eq!(parse_menu_id(&id), Some(MenuAction::Device { role, name: name.to_string() }), "{id:?}");
            }
        }
        assert_eq!(parse_menu_id("dev:a:X"), Some(MenuAction::Device { role: Role::Right, name: "X".into() }));
        assert_eq!(parse_menu_id("dev:b:X"), Some(MenuAction::Device { role: Role::Left, name: "X".into() }));
        assert_eq!(parse_menu_id("dev:src:X"), Some(MenuAction::Device { role: Role::Sink, name: "X".into() }));
    }

    #[test]
    fn none_is_only_valid_for_the_hearing_aid() {
        assert_eq!(parse_menu_id("dev:b:"), Some(MenuAction::Device { role: Role::Left, name: String::new() }));
        assert_eq!(parse_menu_id("dev:a:"), None);
        assert_eq!(parse_menu_id("dev:src:"), None);
    }

    #[test]
    fn malformed_menu_ids_are_rejected() {
        for bad in ["", "nope", "dev", "dev:", "dev:a", "dev:x:Name", "dev:A:Name", "Toggle", "toggle:1", "refresh "] {
            assert_eq!(parse_menu_id(bad), None, "{bad:?}");
        }
    }

    // ---- profiles and the setup bridge ----

    fn stored() -> Vec<Profile> {
        vec![
            Profile { offset_ms: 195, mono: false, vol_left: 90, vol_right: 110, ..Profile::new("p1", "EV", "Phonak", "EarPods") },
            Profile { offset_ms: -40, ..Profile::new("p3", "SALON", "JBL", "Realtek Out") },
        ]
    }

    fn save_json(profiles: &str, active: &str) -> String {
        format!(r#"{{"profiles":{profiles},"active":{active}}}"#)
    }

    fn parsed(profiles: &str, active: &str) -> Option<ProfileSave> {
        parse_profile_save(&save_json(profiles, active))
    }

    #[test]
    fn profile_save_is_one_command_with_the_json_kept_whole() {
        let msg = format!("profile:save:{}", save_json(r#"[{"id":null,"name":"A: b","left":"x:y","right":null}]"#, "0"));
        let Some(Command::ProfileSave(Some(save))) = parse_command(&msg) else { panic!("{msg}") };
        assert_eq!(save.entries, vec![SaveEntry { id: None, name: "A: b".into(), left: "x:y".into(), right: String::new() }]);
        assert_eq!(save.active, 0);
        // A broken message is still a command, so the page gets its state push.
        assert_eq!(parse_command("profile:save:{"), Some(Command::ProfileSave(None)));
        assert_eq!(parse_command("profile:save:"), Some(Command::ProfileSave(None)));
    }

    #[test]
    fn profile_save_fields_are_checked() {
        let one = |entry: &str| parsed(&format!("[{entry}]"), "0");
        assert!(one(r#"{"id":"p1","name":"EV","left":"A","right":"B"}"#).is_some());
        // Trimmed; an empty or blank name becomes Profil n (n counts from 1 in the message).
        let two = parsed(r#"[{"id":null,"name":"  EV  ","left":" A ","right":"B"},{"id":null,"name":"  ","left":null,"right":null}]"#, "1").unwrap();
        assert_eq!((two.entries[0].name.as_str(), two.entries[0].left.as_str()), ("EV", "A"));
        assert_eq!(two.entries[1].name, "Profil 2");
        assert_eq!(two.active, 1);
        // Names: 24 characters fit (not bytes), 25 do not, no line breaks inside.
        assert!(one(&format!(r#"{{"id":null,"name":"{}","left":"A","right":"B"}}"#, "İ".repeat(24))).is_some());
        assert!(one(&format!(r#"{{"id":null,"name":"{}","left":"A","right":"B"}}"#, "x".repeat(25))).is_none());
        assert!(one(r#"{"id":null,"name":"a\nb","left":"A","right":"B"}"#).is_none());
        assert!(one(r#"{"id":null,"name":"a\rb","left":"A","right":"B"}"#).is_none());
        // Device texts: no line breaks, strings or null only.
        assert!(one(r#"{"id":null,"name":"x","left":"A\nB","right":"B"}"#).is_none());
        assert!(one(r#"{"id":null,"name":"x","left":"A","right":5}"#).is_none());
        assert!(one(r#"{"id":5,"name":"x","left":"A","right":"B"}"#).is_none());
        assert!(one(r#"{"id":null,"name":7,"left":"A","right":"B"}"#).is_none());
        // Missing devices are fine, also both; a profile may be saved half set up.
        assert!(one(r#"{"id":null,"name":"x"}"#).is_some());
    }

    #[test]
    fn profile_save_left_and_right_must_differ() {
        let one = |l: &str, r: &str| parsed(&format!(r#"[{{"id":null,"name":"x","left":"{l}","right":"{r}"}}]"#), "0");
        assert!(one("Kulaklık (EarPods)", "Kulaklık (EarPods)").is_none());
        assert!(one("Kulaklık (EarPods)", "earpods").is_none(), "one selects the other's device");
        assert!(one("Kulaklık (EarPods)", "Kulaklıklar (Phonak)").is_some());
        assert!(one("", "").is_some(), "no device is not the same device");
    }

    #[test]
    fn profile_save_count_and_active_index_are_checked() {
        let entry = r#"{"id":null,"name":"x","left":"A","right":"B"}"#;
        let list = |n: usize| format!("[{}]", vec![entry; n].join(","));
        assert!(parsed("[]", "0").is_none(), "at least one profile");
        assert!(parsed(&list(1), "0").is_some());
        assert!(parsed(&list(8), "7").is_some());
        assert!(parsed(&list(9), "0").is_none(), "at most eight");
        assert!(parsed(&list(2), "2").is_none());
        assert!(parsed(&list(2), "-1").is_none());
        assert!(parsed(&list(2), "1.5").is_none());
        assert!(parsed(&list(2), r#""1""#).is_none());
        assert!(parse_profile_save(r#"{"profiles":[{"name":"x"}]}"#).is_none(), "no active");
        assert!(parse_profile_save(r#"{"active":0}"#).is_none());
        assert!(parse_profile_save("[]").is_none());
        assert!(parse_profile_save("").is_none());
    }

    #[test]
    fn a_known_id_keeps_its_calibration_and_takes_the_new_name_and_devices() {
        let save = parsed(
            r#"[{"id":"p3","name":"Yeni","left":"Phonak","right":"Hoparlör"},{"id":"p1","name":"EV","left":"Phonak","right":"EarPods"}]"#,
            "1",
        )
        .unwrap();
        let (list, active) = apply_profile_save(&stored(), "Sink", &save).unwrap();
        assert_eq!(active, "p1");
        assert_eq!(list.len(), 2);
        // Order follows the message.
        assert_eq!(list[0], Profile { offset_ms: -40, ..Profile::new("p3", "Yeni", "Phonak", "Hoparlör") });
        assert_eq!(list[1], stored()[0]);
    }

    #[test]
    fn a_null_id_makes_a_new_profile_with_default_calibration_and_a_fresh_id() {
        let save = parsed(
            r#"[{"id":"p1","name":"EV","left":"Phonak","right":"EarPods"},{"id":null,"name":"Yeni","left":"A","right":"B"},{"id":null,"name":"","left":null,"right":null}]"#,
            "1",
        )
        .unwrap();
        let (list, active) = apply_profile_save(&stored(), "Sink", &save).unwrap();
        // p3 is deleted but still counts, so the numbering goes on from it.
        assert_eq!((list[1].id.as_str(), list[2].id.as_str()), ("p4", "p5"));
        assert_eq!(list[1], Profile::new("p4", "Yeni", "A", "B"));
        assert_eq!(list[2].name, "Profil 3");
        assert_eq!(active, "p4");
        assert_eq!((list[1].offset_ms, list[1].mono, list[1].vol_left, list[1].vol_right), (0, true, 100, 100));
    }

    #[test]
    fn stored_profiles_missing_from_the_message_are_deleted_and_an_unknown_id_is_new() {
        let save = parsed(r#"[{"id":"zzz","name":"Yeni","left":"A","right":"B"}]"#, "0").unwrap();
        let (list, active) = apply_profile_save(&stored(), "Sink", &save).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].id.as_str(), active.as_str()), ("p4", "p4"));
        // First launch: nothing stored yet.
        let (list, active) = apply_profile_save(&[], "Sink", &save).unwrap();
        assert_eq!((list[0].id.as_str(), active.as_str()), ("p1", "p1"));
    }

    #[test]
    fn the_sink_device_and_a_repeated_id_make_the_save_invalid() {
        let sink = parsed(r#"[{"id":null,"name":"x","left":"Hoparlör (Steam Streaming Speakers)","right":"B"}]"#, "0").unwrap();
        assert_eq!(apply_profile_save(&stored(), "steam", &sink), None);
        let right = parsed(r#"[{"id":null,"name":"x","left":"Phonak","right":"Hoparlör (Steam Streaming Speakers)"}]"#, "0").unwrap();
        assert_eq!(apply_profile_save(&stored(), "Steam", &right), None);
        let short = parsed(r#"[{"id":null,"name":"x","left":"Phonak","right":"Realtek Digital Output"}]"#, "0").unwrap();
        assert_eq!(apply_profile_save(&stored(), "Realtek Digital Output (Realtek(R) Audio)", &short), None);
        assert!(apply_profile_save(&stored(), "", &right).is_some(), "no sink chosen: nothing is refused");
        let twice = parsed(r#"[{"id":"p1","name":"a","left":"A","right":"B"},{"id":"p1","name":"b","left":"C","right":"D"}]"#, "0").unwrap();
        assert_eq!(apply_profile_save(&stored(), "Sink", &twice), None);
    }

    #[test]
    fn state_carries_profiles_with_resolved_device_names() {
        let devices = names(&["Kulaklıklar (L-Phonak işitme cihazı)", "Kulaklık (EarPods)"]);
        let s = Settings { profiles: stored(), active_profile: Some("p3".into()), ..settings() };
        let v = state_json(&s, false, false, None, Some(&devices));
        assert_eq!(v["setup"], false);
        assert_eq!(v["profile"], "p3");
        let list = v["profiles"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], "p1");
        assert_eq!(list[0]["name"], "EV");
        assert_eq!(list[0]["left"], "Kulaklıklar (L-Phonak işitme cihazı)", "needle resolved to the full name");
        assert_eq!(list[0]["right"], "Kulaklık (EarPods)");
        assert_eq!(list[1]["left"], "JBL", "not connected: the stored text");
        // No list read yet: the stored text; an empty ear is null.
        let v = state_json(&Settings { profiles: vec![Profile::new("p1", "EV", "", "EarPods")], ..s.clone() }, false, false, None, None);
        assert_eq!((v["profiles"][0]["left"].clone(), v["profiles"][0]["right"].clone()), (Value::Null, "EarPods".into()));
    }

    #[test]
    fn state_without_profiles_asks_for_setup() {
        let v = state_json(&settings(), false, false, None, None);
        assert_eq!(v["setup"], true);
        assert_eq!(v["profile"], Value::Null);
        assert_eq!(v["profiles"], json!([]));
    }

    #[test]
    fn device_list_entries_carry_the_bluetooth_state_and_the_label() {
        let paired = vec![
            PairedDevice { name: "L-Phonak işitme cihazı".into(), connected: true },
            PairedDevice { name: "JBL Flip 4".into(), connected: false },
        ];
        let devices = names(&[
            "Kulaklıklar (L-Phonak işitme cihazı)",
            "Kulaklık (EarPods)",
            "Hoparlör (JBL Flip 4)",
            "Hoparlör (Steam Streaming Speakers)",
        ]);
        let list = picker_entries(&devices, &paired, &[], "Steam");
        let want = |name: &str, bt: Option<bool>, label: &str| PickerDevice { name: name.into(), bt, le: false, label: label.into(), quiet: false };
        assert_eq!(
            list,
            vec![
                want("Kulaklıklar (L-Phonak işitme cihazı)", Some(true), "L-Phonak işitme cihazı"),
                want("Kulaklık (EarPods)", None, "EarPods"),
                want("Hoparlör (JBL Flip 4)", Some(false), "JBL Flip 4"),
            ],
            "the sink is not listed"
        );
        let json: Value = serde_json::from_str(&picker_json(&list)).unwrap();
        assert_eq!(json[1], json!({ "name": "Kulaklık (EarPods)", "bt": null, "le": false, "label": "EarPods", "quiet": false }));
        assert_eq!(json[2]["bt"], false);
        // A link going down changes the list, which is what makes the host push it again.
        let down = vec![PairedDevice { name: "L-Phonak işitme cihazı".into(), connected: false }];
        assert_ne!(picker_entries(&devices, &down, &[], "Steam"), list);
    }

    #[test]
    fn roles_have_stable_order_and_titles() {
        assert_eq!(Role::ALL.map(Role::index), [0, 1, 2]);
        assert_eq!(Role::Right.title(), "Sağ kulak (kablolu)");
        assert_eq!(Role::Left.title(), "Sol kulak (işitme cihazı)");
        assert_eq!(Role::Sink.title(), "Ses kaynağı (yutak)");
    }

    #[test]
    fn lip_sync_bridge_setting_parses_and_appears_in_settings_json() {
        assert_eq!(parse_command("set:bridge:1"), Some(Command::LipSyncBridge(true)));
        assert_eq!(parse_command("set:bridge:0"), Some(Command::LipSyncBridge(false)));
        assert_eq!(parse_command("set:bridge:2"), None);
        let mut s = settings();
        assert_eq!(settings_json(&s, None, None, &[])["bridge"], false);
        s.lip_sync_bridge = true;
        assert_eq!(settings_json(&s, None, None, &[])["bridge"], true);
    }

    #[test]
    fn check_and_report_commands_parse() {
        assert_eq!(parse_command("note:check:1"), Some(Command::NoteCheck(CheckStep::Start)));
        assert_eq!(parse_command("note:check:ok"), Some(Command::NoteCheck(CheckStep::Confirm)));
        assert_eq!(parse_command("note:check:0"), Some(Command::NoteCheck(CheckStep::End)));
        assert_eq!(parse_command("report"), Some(Command::Report));
        assert_eq!(parse_command("report:open"), Some(Command::ReportOpen));
        for bad in ["note:check", "note:check:2", "note:check:ok:1", "report:", "report:https://example.com"] {
            assert_eq!(parse_command(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_bluetooth_ear_that_returns_beside_a_playing_one_is_asked_about() {
        let here = Glance { bt: [false, true], ..glance() };
        let gone = Glance { ears: [here.ears[0].clone(), ("Aid".into(), "missing")], bt: [false, false], ..here.clone() };
        assert_eq!(note(&gone, &here), Some(json!({ "kind": "back", "ear": "L", "label": "Aid", "ask": true })));
        // A wired ear (or an unknown transport) is not asked about.
        assert_eq!(note(&gone, &Glance { bt: [false, false], ..here.clone() }).unwrap().get("ask"), None);
        // Nothing to compare against while the other ear is silent.
        let alone = |g: &Glance| Glance { ears: [("EarPods".into(), "missing"), g.ears[1].clone()], ..g.clone() };
        assert_eq!(note(&alone(&gone), &alone(&here)).unwrap().get("ask"), None);
    }

    #[test]
    fn glances_know_which_ears_play_over_bluetooth() {
        let mut b = status("Aid", DeviceState::Playing);
        b.transport = Some(Transport::Classic);
        let mut a = status("Wired", DeviceState::Playing);
        a.transport = Some(Transport::Wired);
        let st = session_status(status("Sink", DeviceState::Playing), a, b.clone());
        assert_eq!(Glance::new(&settings(), false, Some(&st)).bt, [false, true]);
        assert_eq!(bt_link(&b), Some(Link::Classic));
        b.transport = Some(Transport::LeAudio);
        assert_eq!(bt_link(&b), Some(Link::Le));
        for t in [None, Some(Transport::Bluetooth), Some(Transport::HandsFree), Some(Transport::Wired)] {
            b.transport = t;
            assert_eq!(bt_link(&b), None, "{t:?}");
        }
        b = DeviceStatus { transport: Some(Transport::Classic), ..status("Aid", DeviceState::Missing) };
        assert_eq!(bt_link(&b), None, "not playing");
    }

    #[test]
    fn a_check_swallows_its_own_changes_and_ends_for_anything_else() {
        let tick = json!({ "kind": "tick", "on": true });
        let delay = json!({ "kind": "delay", "ms": 190 });
        let lost = json!({ "kind": "lost", "ear": "L", "label": "Aid" });
        assert_eq!(check_news(true, Some(tick.clone())), (None, false));
        assert_eq!(check_news(true, Some(delay.clone())), (None, false));
        assert_eq!(check_news(false, Some(delay.clone())), (Some(delay), false));
        for other in [lost, json!({ "kind": "power", "on": false }), json!({ "kind": "profile", "name": "x" })] {
            assert_eq!(check_news(true, Some(other.clone())), (Some(other.clone()), true));
            assert_eq!(check_news(false, Some(other.clone())), (Some(other), false));
        }
        assert_eq!(check_news(true, None), (None, false));
        // What the check changed is no news afterwards; a lost ear still is.
        let mut seen = glance();
        seen.settle(false, 195);
        let after = Glance { offset: 195, ..glance() };
        assert_eq!(note(&seen, &after), None);
        let lost = Glance { ears: [after.ears[0].clone(), ("Aid".into(), "missing")], ..after };
        assert_eq!(note(&seen, &lost).unwrap()["kind"], "lost");
    }

    #[test]
    fn no_source_is_a_choice_to_make_and_no_fault_of_the_ears() {
        let st = session_status(
            status("", DeviceState::Missing),
            status("Wired", DeviceState::Error("waiting".into())),
            status("Aid", DeviceState::Missing),
        );
        let s = Settings { src: String::new(), ..settings() };
        let v = state_json(&s, false, false, Some(&st), None);
        assert_eq!((&v["sink"]["state"], &v["sink"]["label"]), (&json!("unused"), &json!("")));
        assert_eq!((&v["right"]["state"], &v["left"]["state"]), (&json!("idle"), &json!("missing")));
        assert_eq!(Glance::new(&s, false, Some(&st)).lost(), [true, false]);
        let list = names(&["Phonak"]);
        assert_eq!(picker_devices(&list, ""), list);
        assert_eq!(settings_json(&s, None, Some(&list), &[])["sources"][0]["on"], false);
    }

    #[test]
    fn device_lines_name_the_state_and_the_error() {
        let st = session_status(
            status("Sink", DeviceState::Playing),
            status("Wired", DeviceState::Error("boom".into())),
            status("Aid", DeviceState::Missing),
        );
        assert_eq!(device_lines(&settings(), Some(&st)), ["source: playing", "left: missing", "right: error: boom"].map(String::from));
        assert_eq!(device_lines(&Settings { src: String::new(), ..settings() }, None)[0], "source: unused");
    }

    #[test]
    fn a_save_takes_a_quiet_source_only_when_the_chosen_one_is_not_there() {
        let devices = names(&["Kulaklık (EarPods)", "CABLE Input (VB-Audio Virtual Cable)", "Realtek Digital Output (Realtek(R) Audio)"]);
        let s = Settings { src: String::new(), a: "EarPods".into(), b: String::new(), ..settings() };
        let pick = |s: &Settings| source_after_save(s, &devices, &[], &[]);
        assert_eq!(pick(&s).as_deref(), Some("Realtek Digital Output (Realtek(R) Audio)"));
        assert_eq!(pick(&Settings { src: "Unplugged".into(), ..s.clone() }).as_deref(), Some("Realtek Digital Output (Realtek(R) Audio)"));
        assert_eq!(pick(&Settings { src: "CABLE".into(), ..s.clone() }), None, "the chosen one is there");
        // An ear of any profile is not free, not only the active one's.
        let s = Settings { profiles: vec![Profile::new("p2", "x", "Realtek Digital", "CABLE")], ..s };
        assert_eq!(pick(&s), None);
    }
}
