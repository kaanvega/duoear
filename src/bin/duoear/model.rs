//! Small pure helpers (limits, the UI's message format, the state object it
//! receives) kept apart from the window code so they can be unit tested.

use duoear::{DeviceState, DeviceStatus, Settings, Status};
use serde_json::{json, Value};

/// Delay range offered by the GUI, in ms (negative: the hearing aid waits).
pub const OFFSET_MIN: i32 = -100;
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// The page finished loading; answer with a state push.
    Ready,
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
/// non-numeric value, flag other than 0/1) gives `None`; numbers are clamped.
pub fn parse_command(msg: &str) -> Option<Command> {
    let parts: Vec<&str> = msg.split(':').collect();
    match parts.as_slice() {
        ["ready"] => Some(Command::Ready),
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

fn device_json(needle: &str, status: Option<&DeviceStatus>) -> Value {
    json!({ "label": needle, "state": device_state_word(needle, status) })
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
        assert_eq!(clamp_offset(-500), -100);
        assert_eq!(clamp_offset(900), 500);
        assert_eq!(clamp_offset(180), 180);
        assert_eq!(step_offset(498, 5), 500);
        assert_eq!(step_offset(-98, -5), -100);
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
        assert_eq!(parse_command("offset:-9999"), Some(Command::Offset(-100)));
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
