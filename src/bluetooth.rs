//! Bluetooth link check. The audio API cannot tell that a Bluetooth headset has
//! lost its link: Windows keeps listing its output as an active endpoint and a
//! stream to it runs into nothing. The Bluetooth API knows, so the session asks
//! it which paired devices are connected right now.

/// A classic Bluetooth device Windows remembers, and whether it is connected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    pub name: String,
    pub connected: bool,
}

/// The remembered, authenticated and connected classic Bluetooth devices.
/// No inquiry is issued, so this is a quick local lookup (a few ms). Any
/// failure (no Bluetooth radio, API error) gives an empty list, as does every
/// platform other than Windows.
pub fn paired_devices() -> Vec<PairedDevice> {
    #[cfg(windows)]
    {
        windows_paired_devices()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
fn windows_paired_devices() -> Vec<PairedDevice> {
    use std::mem::size_of;
    use windows::Win32::Devices::Bluetooth::{
        BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindNextDevice, BLUETOOTH_DEVICE_INFO,
        BLUETOOTH_DEVICE_SEARCH_PARAMS,
    };
    use windows::Win32::Foundation::{BOOL, HANDLE};

    let params = BLUETOOTH_DEVICE_SEARCH_PARAMS {
        dwSize: size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
        fReturnAuthenticated: BOOL(1),
        fReturnRemembered: BOOL(1),
        fReturnUnknown: BOOL(0),
        fReturnConnected: BOOL(1),
        fIssueInquiry: BOOL(0),
        cTimeoutMultiplier: 0,
        hRadio: HANDLE::default(),
    };
    let mut info = BLUETOOTH_DEVICE_INFO {
        dwSize: size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    // SAFETY: `params` and `info` are fully initialised with correct sizes and
    // outlive the calls; the find handle is closed before returning.
    unsafe {
        let Ok(find) = BluetoothFindFirstDevice(&params, &mut info) else {
            return found;
        };
        loop {
            let len = info.szName.iter().position(|&c| c == 0).unwrap_or(info.szName.len());
            found.push(PairedDevice {
                name: String::from_utf16_lossy(&info.szName[..len]),
                connected: info.fConnected.0 != 0,
            });
            if BluetoothFindNextDevice(find, &mut info).is_err() {
                break;
            }
        }
        let _ = BluetoothFindDeviceClose(find);
    }
    found
}

/// The text inside the last top-level pair of parentheses of an endpoint name
/// (nested parentheses stay inside it). Windows names an audio endpoint
/// `<description> (<device name>)`, so the device name comes last. An
/// unclosed parenthesis runs to the end of the string.
fn parenthesised(endpoint_name: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut last = None;
    for (i, c) in endpoint_name.char_indices() {
        match c {
            '(' => {
                if depth == 0 {
                    start = i + 1;
                }
                depth += 1;
            }
            ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    last = Some(&endpoint_name[start..i]);
                }
            }
            _ => {}
        }
    }
    if depth > 0 {
        last = Some(&endpoint_name[start..]);
    }
    last
}

/// Suffixes Windows itself appends to a Bluetooth device's name in the audio
/// endpoint name, lowercase: the A2DP endpoint (`Kulaklık (WH-1000XM4 Stereo)`)
/// and the telephony endpoint (`... (WH-1000XM4 Hands-Free AG Audio)`).
const ENDPOINT_SUFFIXES: [&str; 3] = [" stereo", " hands-free ag audio", " hands-free"];

/// Whether the Bluetooth device behind an audio endpoint is connected.
///
/// The endpoint name is `<description> (<device name>)`. After trimming and
/// lowercasing, a paired device matches when the text in the parentheses is
/// exactly its name, or its name followed by one of [`ENDPOINT_SUFFIXES`].
/// Nothing else matches, so a switched-off `AirPods` does not claim the
/// endpoint of a connected `AirPods Pro` that is missing from the list. The
/// longest matching name wins (`X` vs `X Stereo`). `None` means this is not a
/// Bluetooth output or the device is unknown: the caller should change nothing.
pub fn link_state(endpoint_name: &str, paired: &[PairedDevice]) -> Option<bool> {
    let inner = crate::session::fold_case(parenthesised(endpoint_name)?.trim());
    paired
        .iter()
        .filter_map(|d| {
            let name = crate::session::fold_case(d.name.trim());
            let matches = !name.is_empty()
                && inner.strip_prefix(name.as_str()).is_some_and(|rest| rest.is_empty() || ENDPOINT_SUFFIXES.contains(&rest));
            matches.then_some((name.len(), d.connected))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, connected)| connected)
}

/// Two-tick rule: a link is only treated as down once it was reported down on
/// two consecutive ticks, so one transient wrong answer changes nothing.
/// `prev_down` is the caller's memory of the last tick.
pub fn confirmed_down(prev_down: &mut bool, link: Option<bool>) -> bool {
    let down = link == Some(false);
    let confirmed = down && *prev_down;
    *prev_down = down;
    confirmed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, connected: bool) -> PairedDevice {
        PairedDevice { name: name.into(), connected }
    }

    fn machine() -> Vec<PairedDevice> {
        vec![dev("L-Phonak işitme cihazı", true), dev("JBL Flip 4", false)]
    }

    #[test]
    fn hearing_aid_endpoint_follows_its_link() {
        let name = "Kulaklıklar (L-Phonak işitme cihazı)";
        assert_eq!(link_state(name, &machine()), Some(true));
        let down = vec![dev("L-Phonak işitme cihazı", false)];
        assert_eq!(link_state(name, &down), Some(false));
    }

    #[test]
    fn hands_free_endpoint_of_the_same_device_matches() {
        let name = "Hands-Free AG Audio (L-Phonak işitme cihazı)";
        assert_eq!(link_state(name, &machine()), Some(true));
        let name = "Kulaklık (L-Phonak işitme cihazı Hands-Free AG Audio)";
        assert_eq!(link_state(name, &machine()), Some(true));
    }

    #[test]
    fn wired_or_unknown_endpoints_give_none() {
        assert_eq!(link_state("Kulaklık (EarPods)", &machine()), None);
        assert_eq!(link_state("Kulaklık (EarPods)", &[]), None);
    }

    #[test]
    fn suffix_after_the_device_name_still_matches() {
        let paired = vec![dev("WH-1000XM4", false)];
        assert_eq!(link_state("Headphones (WH-1000XM4 Stereo)", &paired), Some(false));
        assert_eq!(link_state("Headphones (WH-1000XM4)", &paired), Some(false));
    }

    #[test]
    fn longest_name_wins_on_prefix_collision() {
        let paired = vec![dev("JBL Flip 4", false), dev("JBL Flip 4 Pro", true)];
        assert_eq!(link_state("Hoparlör (JBL Flip 4 Pro)", &paired), Some(true));
        assert_eq!(link_state("Hoparlör (JBL Flip 4)", &paired), Some(false));
        // Only the shorter device is paired: it must not claim the longer name.
        assert_eq!(link_state("Hoparlör (JBL Flip 4 Pro)", &paired[..1]), None);
        // Only the longer device is paired: a shorter endpoint name does not match it.
        assert_eq!(link_state("Hoparlör (JBL Flip 4)", &paired[1..]), None);
    }

    #[test]
    fn disconnected_device_does_not_claim_a_different_one() {
        let paired = vec![dev("AirPods", false)];
        assert_eq!(link_state("Kulaklık (AirPods Pro)", &paired), None);
        assert_eq!(link_state("Kulaklık (AirPods)", &paired), Some(false));
    }

    #[test]
    fn windows_suffixes_match_case_insensitively() {
        let paired = vec![dev("WH-1000XM4", false)];
        for endpoint in [
            "Headphones (WH-1000XM4 Stereo)",
            "Headset (WH-1000XM4 Hands-Free AG Audio)",
            "Headset (WH-1000XM4 Hands-Free)",
            "Headset (wh-1000xm4 HANDS-FREE ag audio)",
        ] {
            assert_eq!(link_state(endpoint, &paired), Some(false), "{endpoint}");
        }
        assert_eq!(link_state("Headset (WH-1000XM4 Mono)", &paired), None);
    }

    #[test]
    fn suffixed_name_beats_the_plain_one() {
        let paired = vec![dev("X", false), dev("X Stereo", true)];
        assert_eq!(link_state("Kulaklık (X Stereo)", &paired), Some(true));
        assert_eq!(link_state("Kulaklık (X)", &paired), Some(false));
    }

    #[test]
    fn matching_ignores_case_and_surrounding_spaces() {
        let paired = vec![dev("  jbl FLIP 4 ", true), dev("L-Phonak İşitme Cihazı", false)];
        assert_eq!(link_state("Hoparlör ( Jbl Flip 4 )", &paired), Some(true));
        assert_eq!(link_state("Kulaklıklar (L-Phonak işitme cihazı)", &paired), Some(false));
    }

    #[test]
    fn name_without_parentheses_gives_none() {
        assert_eq!(link_state("L-Phonak işitme cihazı", &machine()), None);
        assert_eq!(link_state("", &machine()), None);
    }

    #[test]
    fn nested_parentheses_stay_inside_the_group() {
        assert_eq!(parenthesised("Realtek Digital Output (Realtek(R) Audio)"), Some("Realtek(R) Audio"));
        assert_eq!(link_state("Realtek Digital Output (Realtek(R) Audio)", &machine()), None);
        let paired = vec![dev("Realtek(R) Audio", true)];
        assert_eq!(link_state("Realtek Digital Output (Realtek(R) Audio)", &paired), Some(true));
    }

    #[test]
    fn empty_paired_names_never_match() {
        assert_eq!(link_state("Kulaklık (EarPods)", &[dev("", true), dev("  ", true)]), None);
    }

    #[test]
    fn down_needs_two_consecutive_readings() {
        let mut prev = false;
        assert!(!confirmed_down(&mut prev, Some(false)));
        assert!(confirmed_down(&mut prev, Some(false)));
        assert!(confirmed_down(&mut prev, Some(false)));
        // Recovery clears it at once, and a single new down reading is not enough.
        assert!(!confirmed_down(&mut prev, Some(true)));
        assert!(!confirmed_down(&mut prev, Some(false)));
    }

    #[test]
    fn unknown_or_up_readings_break_the_streak() {
        let mut prev = false;
        assert!(!confirmed_down(&mut prev, Some(false)));
        assert!(!confirmed_down(&mut prev, None));
        assert!(!confirmed_down(&mut prev, Some(false)));
        assert!(confirmed_down(&mut prev, Some(false)));
        assert!(!confirmed_down(&mut prev, None));
    }
}
