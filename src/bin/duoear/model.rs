//! Small pure helpers (limits, the UI's message format, the state object it
//! receives) kept apart from the window code so they can be unit tested.

use duoear::{DeviceState, DeviceStatus, Settings, Status};
use serde_json::{json, Value};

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
        format!("DuoEar: açık, {}", offset_text(offset_ms))
    } else {
        "DuoEar: kapalı".to_string()
    }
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
    /// The page wants the list of output devices.
    Devices,
    /// Put the output device `name` (a full device name) in the ear with
    /// backend index `idx`.
    Device { idx: usize, name: String },
    /// Delay in ms, already clamped.
    Offset(i32),
    /// Volume in percent, already clamped, for the output with backend index `idx`
    /// ([`IDX_LEFT`] = hearing aid, [`IDX_RIGHT`] = wired).
    Vol { idx: usize, percent: i32 },
    Stereo(bool),
    Power(bool),
    Tick(bool),
    Lock(bool),
    WinDrag,
    WinMin,
    WinClose,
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
/// `win:min`, ...). Anything malformed (unknown word, missing or extra field,
/// non-numeric value, flag other than 0/1, empty device name) gives `None`;
/// numbers are clamped.
pub fn parse_command(msg: &str) -> Option<Command> {
    // Device names can contain ':', so `dev:<L|R>:<name>` keeps its tail whole.
    if let Some(rest) = msg.strip_prefix("dev:") {
        let mut parts = rest.splitn(2, ':');
        let idx = match parts.next()? {
            "L" => IDX_LEFT,
            "R" => IDX_RIGHT,
            _ => return None,
        };
        let name = parts.next().filter(|n| !n.is_empty())?;
        return Some(Command::Device { idx, name: name.to_string() });
    }
    let parts: Vec<&str> = msg.split(':').collect();
    match parts.as_slice() {
        ["ready"] => Some(Command::Ready),
        ["devices"] => Some(Command::Devices),
        ["offset", v] => Some(Command::Offset(clamp_offset(parse_int(v)?))),
        ["vol", "L", v] => Some(Command::Vol { idx: IDX_LEFT, percent: clamp_vol(parse_int(v)?) }),
        ["vol", "R", v] => Some(Command::Vol { idx: IDX_RIGHT, percent: clamp_vol(parse_int(v)?) }),
        ["stereo", v] => Some(Command::Stereo(parse_flag(v)?)),
        ["power", v] => Some(Command::Power(parse_flag(v)?)),
        ["tick", v] => Some(Command::Tick(parse_flag(v)?)),
        ["lock", v] => Some(Command::Lock(parse_flag(v)?)),
        ["win", "drag"] => Some(Command::WinDrag),
        ["win", "min"] => Some(Command::WinMin),
        ["win", "close"] => Some(Command::WinClose),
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

fn device_json(needle: &str, status: Option<&DeviceStatus>) -> Value {
    let name = status.and_then(|d| d.name.as_deref());
    json!({
        "label": short_label(name.unwrap_or(needle)),
        "name": name,
        "state": device_state_word(needle, status),
    })
}

/// The device list the UI shows: every output but the one the sink needle selects.
pub fn picker_devices(devices: &[String], src_needle: &str) -> Vec<String> {
    devices.iter().filter(|d| !duoear::session::name_matches(d, src_needle)).cloned().collect()
}

/// The new `(a, b)` needles after putting device `name` in the ear with backend
/// index `idx` ([`IDX_RIGHT`] = a, [`IDX_LEFT`] = b). `None` when `name` is the
/// sink's device (its output would feed back into its own input) or when
/// nothing would change. When the other ear already uses `name`, it gets this
/// ear's previous needle (the two ears swap).
pub fn assign_ear(a: &str, b: &str, src: &str, idx: usize, name: &str) -> Option<(String, String)> {
    if duoear::session::name_matches(name, src) {
        return None;
    }
    let (mine, other) = if idx == IDX_RIGHT { (a, b) } else { (b, a) };
    let new_other = if duoear::session::name_matches(name, other) { mine } else { other };
    let (new_a, new_b) = if idx == IDX_RIGHT { (name, new_other) } else { (new_other, name) };
    if (new_a, new_b) == (a, b) {
        return None;
    }
    Some((new_a.to_string(), new_b.to_string()))
}

/// The object `window.duoear.state(...)` receives. `left` is output B (the
/// hearing aid, `settings.b`, `vol[1]`, `status.b`), `right` is output A (the
/// wired headphone, `settings.a`, `vol[0]`, `status.a`).
pub fn state_json(settings: &Settings, busy: bool, tick: bool, status: Option<&Status>) -> Value {
    json!({
        "power": settings.enabled,
        "busy": busy,
        "offset": settings.offset_ms,
        "volL": settings.vol[IDX_LEFT],
        "volR": settings.vol[IDX_RIGHT],
        "stereo": !settings.mono,
        "tick": tick,
        "locked": settings.locked,
        "left": device_json(&settings.b, status.map(|s| &s.b)),
        "right": device_json(&settings.a, status.map(|s| &s.a)),
        "sink": device_json(&settings.src, status.map(|s| &s.sink)),
        "error": status.and_then(|s| s.default_device_error.clone()),
    })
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
            Role::Right => "Sağ kulak (kablolu)",
            Role::Left => "Sol kulak (işitme cihazı)",
            Role::Sink => "Ses kaynağı (yutak)",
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
pub const NONE_LABEL: &str = "(yok)";

/// The check items for one role's submenu: "(yok)" first when `offer_none`
/// (checked while `needle` is empty), then one item per device, checked when
/// it matches `needle`.
pub fn device_entries(role: Role, devices: &[String], needle: &str, offer_none: bool) -> Vec<DeviceEntry> {
    let mut entries = Vec::with_capacity(devices.len() + 1);
    if offer_none {
        entries.push(DeviceEntry {
            label: NONE_LABEL.to_string(),
            id: device_id(role, ""),
            checked: needle.trim().is_empty(),
        });
    }
    entries.extend(devices.iter().map(|name| DeviceEntry {
        label: name.clone(),
        id: device_id(role, name),
        checked: duoear::session::name_matches(name, needle),
    }));
    entries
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
        _ => {}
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
        DeviceStatus { needle: needle.into(), name: None, state }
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
        assert_eq!(parse_command("win:min"), Some(Command::WinMin));
        assert_eq!(parse_command("win:close"), Some(Command::WinClose));
        assert_eq!(parse_command("devices"), Some(Command::Devices));
    }

    #[test]
    fn device_commands_parse_with_the_ear_index_and_the_whole_name() {
        assert_eq!(parse_command("dev:L:Phonak"), Some(Command::Device { idx: 1, name: "Phonak".into() }));
        assert_eq!(parse_command("dev:R:Kulaklık (EarPods)"), Some(Command::Device { idx: 0, name: "Kulaklık (EarPods)".into() }));
        // A ':' inside the name belongs to the name.
        assert_eq!(
            parse_command("dev:L:Headset: Hands-Free AG: x"),
            Some(Command::Device { idx: 1, name: "Headset: Hands-Free AG: x".into() })
        );
        assert_eq!(parse_command("dev:R::"), Some(Command::Device { idx: 0, name: ":".into() }));
        for bad in ["dev", "dev:", "dev:L", "dev:L:", "dev:R:", "dev:X:Name", "dev:l:Name", "devices:1", "devices "] {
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
    fn malformed_commands_are_rejected() {
        for bad in [
            "", "nope", "offset", "offset:", "offset:abc", "offset:1.5", "offset: 5", "offset:5:6", "vol:L", "vol:X:5",
            "vol:L:x", "vol::5", "stereo:2", "stereo:", "power:yes", "tick:-1", "lock:true", "win", "win:resize",
            "ready:1", "READY",
        ] {
            assert_eq!(parse_command(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn state_maps_settings_to_the_right_fields() {
        let v = state_json(&settings(), false, true, None);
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

        let mono = state_json(&Settings { mono: true, enabled: false, ..settings() }, true, false, None);
        assert_eq!((mono["stereo"].clone(), mono["power"].clone(), mono["busy"].clone()), (false.into(), false.into(), true.into()));
    }

    #[test]
    fn state_carries_resolved_names_and_short_labels() {
        let st = Status {
            a: DeviceStatus { needle: "Wired".into(), name: Some("Kulaklık (EarPods)".into()), state: DeviceState::Playing },
            b: DeviceStatus { needle: "Aid".into(), name: None, state: DeviceState::Missing },
            ..session_status(
                DeviceStatus { needle: "Sink".into(), name: Some("VG27AQE5A (NVIDIA High Definition Audio)".into()), state: DeviceState::Playing },
                status("", DeviceState::Missing),
                status("", DeviceState::Missing),
            )
        };
        let v = state_json(&settings(), false, false, Some(&st));
        assert_eq!(v["right"]["name"], "Kulaklık (EarPods)");
        assert_eq!(v["right"]["label"], "EarPods");
        assert_eq!(v["sink"]["name"], "VG27AQE5A (NVIDIA High Definition Audio)");
        assert_eq!(v["sink"]["label"], "VG27AQE5A");
        // Unresolved: no name, the needle is what there is to show.
        assert_eq!(v["left"]["name"], Value::Null);
        assert_eq!(v["left"]["label"], "Aid");
        // No status at all (off): names are null, labels come from the needles.
        let off = state_json(&settings(), false, false, None);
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
        let v = state_json(&settings(), false, false, Some(&st));
        assert_eq!(v["right"]["state"], "playing", "right = A = status.a");
        assert_eq!(v["left"]["state"], "missing", "left = B = status.b");
        assert_eq!(v["sink"]["state"], "error");

        let swapped = session_status(
            status("Sink", DeviceState::Playing),
            status("Wired", DeviceState::Missing),
            status("Aid", DeviceState::Playing),
        );
        let v = state_json(&settings(), false, false, Some(&swapped));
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
        let v = state_json(&Settings { b: String::new(), ..settings() }, false, false, Some(&st));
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

    #[test]
    fn roles_have_stable_order_and_titles() {
        assert_eq!(Role::ALL.map(Role::index), [0, 1, 2]);
        assert_eq!(Role::Right.title(), "Sağ kulak (kablolu)");
        assert_eq!(Role::Left.title(), "Sol kulak (işitme cihazı)");
        assert_eq!(Role::Sink.title(), "Ses kaynağı (yutak)");
    }
}
