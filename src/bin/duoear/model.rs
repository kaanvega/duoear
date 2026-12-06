//! Small pure helpers (limits, labels, status lines) kept apart from the UI
//! code so they can be unit tested.

use duoear::{DeviceState, DeviceStatus};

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

/// How a status dot is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Idle,
}

/// One row of the status block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    pub label: &'static str,
    /// Short state word: "çalıyor", "bağlı değil", "hata", "kullanılmıyor".
    pub word: &'static str,
    /// Resolved device name (or the configured needle while unresolved).
    pub name: String,
    /// Error text, when there is one.
    pub detail: Option<String>,
    pub tone: Tone,
}

pub fn status_line(label: &'static str, d: &DeviceStatus) -> StatusLine {
    let name = d.name.clone().unwrap_or_else(|| d.needle.clone());
    let (word, detail, tone) = match &d.state {
        // An empty needle (hearing aid set to "(yok)") is a choice, not a fault.
        _ if d.needle.trim().is_empty() => ("kullanılmıyor", None, Tone::Idle),
        DeviceState::Playing => ("çalıyor", None, Tone::Good),
        DeviceState::Missing => ("bağlı değil", None, Tone::Warn),
        DeviceState::Error(e) => ("hata", Some(e.clone()), Tone::Bad),
    };
    StatusLine { label, word, name, detail, tone }
}

/// Text shown in a device drop-down for the current needle: the full name of
/// the first listed device it matches, else the needle itself.
pub fn selected_device_text(needle: &str, devices: &[String], none_text: Option<&str>) -> String {
    if needle.trim().is_empty() {
        return none_text.unwrap_or("(seçilmedi)").to_string();
    }
    match devices.iter().find(|n| duoear::session::name_matches(n, needle)) {
        Some(n) => n.clone(),
        None => format!("{needle} (bulunamadı)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(needle: &str, name: Option<&str>, state: DeviceState) -> DeviceStatus {
        DeviceStatus { needle: needle.into(), name: name.map(String::from), state }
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
    fn status_lines_cover_every_state() {
        let ok = status_line("Kablolu", &status("EarPods", Some("Kulaklık (EarPods)"), DeviceState::Playing));
        assert_eq!((ok.word, ok.tone, ok.name.as_str()), ("çalıyor", Tone::Good, "Kulaklık (EarPods)"));

        let missing = status_line("İşitme cihazı", &status("Phonak", None, DeviceState::Missing));
        assert_eq!((missing.word, missing.tone, missing.name.as_str()), ("bağlı değil", Tone::Warn, "Phonak"));

        let bad = status_line("Yutak", &status("Realtek", Some("Realtek Digital Output"), DeviceState::Error("x".into())));
        assert_eq!((bad.word, bad.tone, bad.detail.as_deref()), ("hata", Tone::Bad, Some("x")));

        let none = status_line("İşitme cihazı", &status("", None, DeviceState::Missing));
        assert_eq!((none.word, none.tone), ("kullanılmıyor", Tone::Idle));
    }

    #[test]
    fn drop_down_text_resolves_needles() {
        let devices = vec!["Kulaklık (EarPods)".to_string(), "Realtek Digital Output".to_string()];
        assert_eq!(selected_device_text("earpods", &devices, None), "Kulaklık (EarPods)");
        assert_eq!(selected_device_text("Phonak", &devices, None), "Phonak (bulunamadı)");
        assert_eq!(selected_device_text("", &devices, Some("(yok)")), "(yok)");
    }
}
