//! Calibration and device choices that survive restarts, key=value lines in
//! settings.txt: %APPDATA%\duoear on Windows, ~/Library/Application Support/duoear
//! on macOS.
//!
//! The first four keys (offset_ms, mono, vol_a, vol_b) are the original format;
//! files written by older versions still load. Unknown or malformed lines are
//! ignored and the affected setting keeps its default (or, for
//! [`Settings::parse_with`] / [`load_with`], the value of the base settings).

use crate::engine::Ctl;
use crate::{DEFAULT_A, DEFAULT_B, DEFAULT_SRC};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub offset_ms: i32,
    pub mono: bool,
    pub vol: [i32; 2],
    /// Name needle of the sink (capture) device.
    pub src: String,
    /// Name needle of output A (wired).
    pub a: String,
    /// Name needle of output B (Bluetooth). Empty means "no B device".
    pub b: String,
    /// Windows only: make the sink the default output while the session runs.
    pub manage_default_device: bool,
    /// Tray GUI: the session was switched on when the program last ran, so it
    /// starts on again. The console front end ignores it but keeps it.
    pub enabled: bool,
    /// Tray GUI: the delay is locked once it is calibrated, so nothing (UI,
    /// hotkeys) can change it by accident.
    pub locked: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            offset_ms: 0,
            mono: true,
            vol: [100, 100],
            src: DEFAULT_SRC.into(),
            a: DEFAULT_A.into(),
            b: DEFAULT_B.into(),
            manage_default_device: false,
            enabled: true,
            locked: false,
        }
    }
}

#[cfg(target_os = "macos")]
fn config_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library").join("Application Support"))
}

#[cfg(not(target_os = "macos"))]
fn config_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?))
}

/// The directory that holds settings.txt and other small state files.
pub fn data_dir() -> Option<PathBuf> {
    Some(config_dir()?.join("duoear"))
}

fn path() -> Option<PathBuf> {
    Some(data_dir()?.join("settings.txt"))
}

pub fn load() -> Settings {
    load_with(Settings::default())
}

/// Like [`load`], but keys missing from the file (or a missing file) take
/// their value from `base` instead of from [`Settings::default`]. The tray GUI
/// uses this to default `manage_default_device` to on while the console front
/// end keeps its default of off.
pub fn load_with(base: Settings) -> Settings {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| Settings::parse_with(&text, base.clone()))
        .unwrap_or(base)
}

/// Settings values live on one line, so line breaks cannot be stored.
fn one_line(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

impl Settings {
    pub fn parse(text: &str) -> Self {
        Self::parse_with(text, Self::default())
    }

    /// Parses `text` on top of `base`: only keys present and valid in the text
    /// change anything.
    pub fn parse_with(text: &str, base: Self) -> Self {
        let mut s = base;
        let text = text.trim_start_matches('\u{feff}');
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "offset_ms" => s.offset_ms = value.parse().unwrap_or(s.offset_ms),
                "mono" => s.mono = value.parse().unwrap_or(s.mono),
                "vol_a" => s.vol[0] = value.parse().unwrap_or(s.vol[0]),
                "vol_b" => s.vol[1] = value.parse().unwrap_or(s.vol[1]),
                // An empty sink or A needle is a damaged line, not a choice;
                // an empty B needle is a valid "I have no B device".
                "device_src" if !value.is_empty() => s.src = value.into(),
                "device_a" if !value.is_empty() => s.a = value.into(),
                "device_b" => s.b = value.into(),
                "manage_default_device" => {
                    s.manage_default_device = value.parse().unwrap_or(s.manage_default_device)
                }
                "enabled" => s.enabled = value.parse().unwrap_or(s.enabled),
                "locked" => s.locked = value.parse().unwrap_or(s.locked),
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "offset_ms={}\nmono={}\nvol_a={}\nvol_b={}\ndevice_src={}\ndevice_a={}\ndevice_b={}\nmanage_default_device={}\nenabled={}\nlocked={}\n",
            self.offset_ms,
            self.mono,
            self.vol[0],
            self.vol[1],
            one_line(&self.src),
            one_line(&self.a),
            one_line(&self.b),
            self.manage_default_device,
            self.enabled,
            self.locked,
        )
    }

    /// Settings with the live calibration taken from `ctl` and defaults for the rest.
    pub fn from_ctl(ctl: &Ctl) -> Self {
        let mut s = Self::default();
        s.update_from_ctl(ctl);
        s
    }

    /// Copies the live calibration (offset, mono, volumes) from `ctl`, leaving
    /// the device choices alone.
    pub fn update_from_ctl(&mut self, ctl: &Ctl) {
        self.offset_ms = ctl.offset_ms.load(Relaxed);
        self.mono = ctl.mono.load(Relaxed);
        self.vol = [ctl.vol[0].load(Relaxed), ctl.vol[1].load(Relaxed)];
    }

    pub fn apply(&self, ctl: &Ctl) {
        ctl.offset_ms.store(self.offset_ms.clamp(-1000, 1000), Relaxed);
        ctl.mono.store(self.mono, Relaxed);
        ctl.vol[0].store(self.vol[0].clamp(0, 200), Relaxed);
        ctl.vol[1].store(self.vol[1].clamp(0, 200), Relaxed);
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&p, self.to_text()) {
            eprintln!("ayarlar kaydedilemedi ({}): {e}", p.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let s = Settings {
            offset_ms: 185,
            mono: false,
            vol: [80, 130],
            src: "Realtek Digital Output".into(),
            a: "EarPods = USB".into(), // '=' inside a value must survive
            b: "Phonak".into(),
            manage_default_device: true,
            enabled: false,
            locked: true,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
    }

    #[test]
    fn bad_lines_fall_back_to_defaults() {
        let s = Settings::parse("offset_ms=abc\nnonsense\nvol_b=70\n");
        assert_eq!(s, Settings { vol: [100, 70], ..Settings::default() });
    }

    #[test]
    fn old_four_key_file_still_loads_with_device_defaults() {
        let s = Settings::parse("offset_ms=185\nmono=false\nvol_a=90\nvol_b=110\n");
        assert_eq!(s.offset_ms, 185);
        assert!(!s.mono);
        assert_eq!(s.vol, [90, 110]);
        assert_eq!(s.src, DEFAULT_SRC);
        assert_eq!(s.a, DEFAULT_A);
        assert_eq!(s.b, DEFAULT_B);
        assert!(!s.manage_default_device);
        assert!(s.enabled, "a file without the key means enabled");
        assert!(!s.locked, "a file without the key means unlocked");
    }

    #[test]
    fn locked_key_parses_and_ignores_damaged_values() {
        assert!(Settings::parse("locked=true").locked);
        assert!(!Settings::parse("locked=false").locked);
        assert!(!Settings::parse("locked=maybe").locked, "unparsable bool keeps the default");
        assert!(Settings { locked: true, ..Settings::default() }.to_text().contains("locked=true\n"));
    }

    #[test]
    fn enabled_key_parses_and_ignores_damaged_values() {
        assert!(!Settings::parse("enabled=false").enabled);
        assert!(Settings::parse("enabled=true").enabled);
        assert!(Settings::parse("enabled=maybe").enabled, "unparsable bool keeps the default");
    }

    #[test]
    fn parse_with_uses_the_base_for_missing_keys_only() {
        let base = Settings { manage_default_device: true, offset_ms: 55, ..Settings::default() };
        // Key absent: the base value wins (the GUI default of "manage default device on").
        let s = Settings::parse_with("vol_a=70
", base.clone());
        assert!(s.manage_default_device);
        assert_eq!((s.offset_ms, s.vol[0]), (55, 70));
        // Key present: the file wins, also when it says false.
        assert!(!Settings::parse_with("manage_default_device=false
", base.clone()).manage_default_device);
        // Damaged value: the base value stays.
        assert!(Settings::parse_with("manage_default_device=maybe
", base).manage_default_device);
        // The plain parser (console front end) still defaults to off.
        assert!(!Settings::parse("vol_a=70
").manage_default_device);
    }

    #[test]
    fn device_keys_parse_and_ignore_damaged_values() {
        let s = Settings::parse(
            "device_src=BlackHole\ndevice_a=\ndevice_b=\nmanage_default_device=maybe\n\u{feff}junk\n",
        );
        assert_eq!(s.src, "BlackHole");
        assert_eq!(s.a, DEFAULT_A, "empty A needle is ignored");
        assert_eq!(s.b, "", "empty B needle means no B device");
        assert!(!s.manage_default_device, "unparsable bool keeps the default");
        assert!(Settings::parse("manage_default_device=true").manage_default_device);
    }

    #[test]
    fn leading_bom_does_not_hide_the_first_key() {
        assert_eq!(Settings::parse("\u{feff}offset_ms=42\n").offset_ms, 42);
    }

    #[test]
    fn line_breaks_in_values_are_flattened_when_saving() {
        let s = Settings { a: "bad\nname\r".into(), ..Settings::default() };
        let back = Settings::parse(&s.to_text());
        assert_eq!(back.a, "bad name");
        assert_eq!(back.offset_ms, 0, "later keys must not be swallowed");
    }

    #[test]
    fn update_from_ctl_keeps_device_choices() {
        let ctl = Ctl::default();
        ctl.offset_ms.store(77, Relaxed);
        let mut s = Settings { b: "Other".into(), ..Settings::default() };
        s.update_from_ctl(&ctl);
        assert_eq!(s.offset_ms, 77);
        assert_eq!(s.b, "Other");
    }
}
