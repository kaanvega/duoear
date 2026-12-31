//! Calibration and device choices that survive restarts, key=value lines in
//! settings.txt: %APPDATA%\duoear on Windows, ~/Library/Application Support/duoear
//! on macOS.
//!
//! The first four keys (offset_ms, mono, vol_a, vol_b) are the original format;
//! files written by older versions still load. Unknown or malformed lines are
//! ignored and the affected setting keeps its default (or, for
//! [`Settings::parse_with`] / [`load_with`], the value of the base settings).
//!
//! Profiles (a device pair with its own delay, volumes and channel mode) are
//! `profile.<id>.<field>` lines plus `active_profile=<id>`. The plain keys
//! above always hold the active profile's values, so a build that knows
//! nothing about profiles (it ignores the unknown keys) still reads a working
//! configuration.

use crate::tf;
use crate::engine::Ctl;
use crate::i18n::Language;
use crate::{DEFAULT_A, DEFAULT_B, DEFAULT_SRC};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

/// Most profiles that can exist at once.
pub const MAX_PROFILES: usize = 8;
/// Longest profile name, in characters.
pub const MAX_PROFILE_NAME: usize = 24;

/// The name a profile gets when it has none; `n` counts from 1.
pub fn default_profile_name(n: usize) -> String {
    tf!("Profil {n}", "Profile {n}")
}

/// A device pair with the calibration that belongs to it (the delay depends on
/// the pair). The left ear is output B, the right ear is output A.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Name needle of the left ear (output B). Empty means "no device".
    pub left: String,
    /// Name needle of the right ear (output A). Empty means "no device".
    pub right: String,
    pub offset_ms: i32,
    /// Delay while the pair runs over LE Audio; None until calibrated.
    pub offset_le_ms: Option<i32>,
    pub mono: bool,
    pub vol_left: i32,
    pub vol_right: i32,
}

impl Profile {
    /// A profile with the default calibration (no delay, full volume, mono).
    pub fn new(id: &str, name: &str, left: &str, right: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            left: left.into(),
            right: right.into(),
            offset_ms: 0,
            offset_le_ms: None,
            mono: true,
            vol_left: 100,
            vol_right: 100,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Delay for classic (and wired or unknown) outputs.
    pub offset_ms: i32,
    /// Delay while an LE Audio output plays; None until calibrated.
    pub offset_le_ms: Option<i32>,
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
    /// Windows only: play outputs on a low-latency WASAPI stream.
    pub le_low_latency: bool,
    /// Expose a local loopback HTTP bridge (`127.0.0.1:41920`) for the
    /// browser lip-sync extension. Off unless the user asks for it.
    pub lip_sync_bridge: bool,
    /// Tray GUI: the tray icon moves with the sound.
    pub tray_live: bool,
    /// Tray GUI: a small card appears by the tray when something changes while
    /// the window is closed.
    pub tray_notes: bool,
    /// The language of the program's text.
    pub language: Language,
    /// Tray GUI: the session was switched on when the program last ran, so it
    /// starts on again. The console front end ignores it but keeps it.
    pub enabled: bool,
    /// Tray GUI: the delay is locked once it is calibrated, so nothing (UI,
    /// hotkeys) can change it by accident.
    pub locked: bool,
    /// Saved device pairs; empty on first launch. While one is active, the live
    /// calibration and device fields above mirror it.
    pub profiles: Vec<Profile>,
    /// Id of the active entry of `profiles`.
    pub active_profile: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            offset_ms: 0,
            offset_le_ms: None,
            mono: true,
            vol: [100, 100],
            src: DEFAULT_SRC.into(),
            a: DEFAULT_A.into(),
            b: DEFAULT_B.into(),
            manage_default_device: false,
            le_low_latency: true,
            lip_sync_bridge: false,
            tray_live: true,
            tray_notes: true,
            language: Language::Auto,
            enabled: true,
            locked: false,
            profiles: Vec::new(),
            active_profile: None,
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
///
/// A missing file is a first launch and gets no profile, even when the built-in
/// defaults name devices; an existing file without profiles (an installation
/// from before profiles) gets one made from its current values.
pub fn load_with(base: Settings) -> Settings {
    let text = path().and_then(|p| read_text(|| std::fs::read(&p)));
    Settings::from_file_text(text.as_deref(), base)
}

/// The settings file's text, `None` when there is no file. A file that is there
/// but cannot be read right now (a scanner or a sync tool holds it) is tried
/// again for a moment: taking it for a first launch would lose the profiles on
/// the next save. Damaged characters cost only the lines they are in.
fn read_text(read: impl Fn() -> std::io::Result<Vec<u8>>) -> Option<String> {
    for _ in 0..20 {
        match read() {
            Ok(bytes) => return Some(String::from_utf8_lossy(&bytes).into_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    None
}

/// Settings values live on one line, so line breaks cannot be stored.
fn one_line(value: &str) -> String {
    value.replace(['\r', '\n'], " ")
}

impl Settings {
    pub fn parse(text: &str) -> Self {
        Self::parse_with(text, Self::default())
    }

    /// The settings for the file content `text` (`None`: there is no file) on
    /// top of `base`, with the profile migration applied. Pure, so the load
    /// decisions can be tested without the file system.
    pub fn from_file_text(text: Option<&str>, base: Self) -> Self {
        match text {
            None => base,
            Some(text) => {
                let mut s = Self::parse_with(text, base);
                s.migrate_legacy();
                s
            }
        }
    }

    /// A settings file from before profiles has none: make one profile named
    /// `Profil 1` from the current values and activate it. Does nothing when
    /// profiles exist or no device is configured.
    pub fn migrate_legacy(&mut self) {
        if !self.profiles.is_empty() || (self.a.trim().is_empty() && self.b.trim().is_empty()) {
            return;
        }
        self.profiles.push(Profile {
            id: "p1".into(),
            name: default_profile_name(1),
            left: self.b.clone(),
            right: self.a.clone(),
            offset_ms: self.offset_ms,
            offset_le_ms: self.offset_le_ms,
            mono: self.mono,
            vol_left: self.vol[1],
            vol_right: self.vol[0],
        });
        self.active_profile = Some("p1".into());
    }

    /// The active profile, if there is one.
    pub fn active(&self) -> Option<&Profile> {
        let id = self.active_profile.as_deref()?;
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Copies the active profile's devices and calibration into the live
    /// fields. Without an active profile nothing changes.
    pub fn copy_active_to_live(&mut self) {
        let Some(p) = self.active().cloned() else { return };
        self.offset_ms = p.offset_ms;
        self.offset_le_ms = p.offset_le_ms;
        self.mono = p.mono;
        self.vol = [p.vol_right, p.vol_left];
        self.a = p.right;
        self.b = p.left;
    }

    /// Makes the profile `id` the active one and loads its values into the live
    /// fields. False (nothing changed) when there is no such profile.
    pub fn activate(&mut self, id: &str) -> bool {
        if !self.profiles.iter().any(|p| p.id == id) {
            return false;
        }
        self.active_profile = Some(id.to_string());
        self.copy_active_to_live();
        true
    }

    /// The delay that is in effect, given whether LE Audio plays
    /// (`Ctl::le_active`).
    pub fn effective_offset(&self, le_active: bool) -> i32 {
        match self.offset_le_ms {
            Some(le) if le_active => le,
            _ => self.offset_ms,
        }
    }

    /// Changes the delay that is in effect, here and in the active profile. The
    /// other transport's value is left alone.
    pub fn set_offset(&mut self, ms: i32, le_active: bool) {
        if le_active {
            self.offset_le_ms = Some(ms);
        } else {
            self.offset_ms = ms;
        }
        self.sync_active_calibration();
    }

    /// Copies the live delays, channel mode and volumes into the active profile.
    pub fn sync_active_calibration(&mut self) {
        let (offset_ms, offset_le_ms, mono, vol) = (self.offset_ms, self.offset_le_ms, self.mono, self.vol);
        let Some(id) = self.active_profile.clone() else { return };
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
            p.offset_ms = offset_ms;
            p.offset_le_ms = offset_le_ms;
            p.mono = mono;
            p.vol_left = vol[1];
            p.vol_right = vol[0];
        }
    }

    /// Copies the live ear devices into the active profile.
    pub fn sync_active_devices(&mut self) {
        let (right, left) = (self.a.clone(), self.b.clone());
        let Some(id) = self.active_profile.clone() else { return };
        if let Some(p) = self.profiles.iter_mut().find(|p| p.id == id) {
            p.right = right;
            p.left = left;
        }
    }

    /// Keeps the profile list usable: at most [`MAX_PROFILES`], every name
    /// set, and an active id that exists (the first profile when it does not).
    fn normalize_profiles(&mut self) {
        self.profiles.truncate(MAX_PROFILES);
        for (i, p) in self.profiles.iter_mut().enumerate() {
            if p.name.trim().is_empty() {
                p.name = default_profile_name(i + 1);
            }
        }
        let known = self.active().is_some();
        if !known {
            self.active_profile = self.profiles.first().map(|p| p.id.clone());
        }
    }

    /// Parses `text` on top of `base`: only keys present and valid in the text
    /// change anything.
    pub fn parse_with(text: &str, base: Self) -> Self {
        let mut s = base;
        let mut profiles: Vec<Profile> = Vec::new();
        let mut active = None;
        let text = text.trim_start_matches('\u{feff}');
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "active_profile" if !value.is_empty() => active = Some(value.to_string()),
                key if key.starts_with("profile.") => {
                    // `profile.<id>.<field>`; the id may itself contain dots.
                    let Some((id, field)) = key["profile.".len()..].rsplit_once('.') else { continue };
                    if id.is_empty() {
                        continue;
                    }
                    let at = match profiles.iter().position(|p| p.id == id) {
                        Some(at) => at,
                        None => {
                            profiles.push(Profile::new(id, "", "", ""));
                            profiles.len() - 1
                        }
                    };
                    let p = &mut profiles[at];
                    match field {
                        "name" => p.name = value.chars().take(MAX_PROFILE_NAME).collect(),
                        "left" => p.left = value.into(),
                        "right" => p.right = value.into(),
                        "offset_ms" => p.offset_ms = value.parse().unwrap_or(p.offset_ms),
                        "offset_le_ms" => p.offset_le_ms = value.parse().ok().or(p.offset_le_ms),
                        "vol_left" => p.vol_left = value.parse().unwrap_or(p.vol_left),
                        "vol_right" => p.vol_right = value.parse().unwrap_or(p.vol_right),
                        "mono" => p.mono = value.parse().unwrap_or(p.mono),
                        _ => {}
                    }
                }
                "offset_ms" => s.offset_ms = value.parse().unwrap_or(s.offset_ms),
                "offset_le_ms" => s.offset_le_ms = value.parse().ok().or(s.offset_le_ms),
                "mono" => s.mono = value.parse().unwrap_or(s.mono),
                "vol_a" => s.vol[0] = value.parse().unwrap_or(s.vol[0]),
                "vol_b" => s.vol[1] = value.parse().unwrap_or(s.vol[1]),
                // An empty sink or A needle keeps the base value (empty, or a
                // platform's built-in name); an empty B needle is a valid "I have no B device".
                "device_src" if !value.is_empty() => s.src = value.into(),
                "device_a" if !value.is_empty() => s.a = value.into(),
                "device_b" => s.b = value.into(),
                "manage_default_device" => {
                    s.manage_default_device = value.parse().unwrap_or(s.manage_default_device)
                }
                "le_low_latency" => s.le_low_latency = value.parse().unwrap_or(s.le_low_latency),
                "lip_sync_bridge" => s.lip_sync_bridge = value.parse().unwrap_or(s.lip_sync_bridge),
                "tray_live" => s.tray_live = value.parse().unwrap_or(s.tray_live),
                "tray_notes" => s.tray_notes = value.parse().unwrap_or(s.tray_notes),
                "language" => s.language = Language::from_code(value).unwrap_or(s.language),
                "enabled" => s.enabled = value.parse().unwrap_or(s.enabled),
                "locked" => s.locked = value.parse().unwrap_or(s.locked),
                _ => {}
            }
        }
        if !profiles.is_empty() {
            s.profiles = profiles;
        }
        if active.is_some() {
            s.active_profile = active;
        }
        if s.profiles.is_empty() {
            s.active_profile = None;
        } else {
            s.normalize_profiles();
            // The active profile is the truth; the plain keys only mirror it.
            s.copy_active_to_live();
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut text = format!(
            "offset_ms={}\nmono={}\nvol_a={}\nvol_b={}\ndevice_src={}\ndevice_a={}\ndevice_b={}\nmanage_default_device={}\nle_low_latency={}\nlip_sync_bridge={}\ntray_live={}\ntray_notes={}\nlanguage={}\nenabled={}\nlocked={}\n",
            self.offset_ms,
            self.mono,
            self.vol[0],
            self.vol[1],
            one_line(&self.src),
            one_line(&self.a),
            one_line(&self.b),
            self.manage_default_device,
            self.le_low_latency,
            self.lip_sync_bridge,
            self.tray_live,
            self.tray_notes,
            self.language.code(),
            self.enabled,
            self.locked,
        );
        if let Some(le) = self.offset_le_ms {
            text.push_str(&format!("offset_le_ms={le}\n"));
        }
        if let Some(id) = &self.active_profile {
            text.push_str(&format!("active_profile={}\n", one_line(id)));
        }
        for p in &self.profiles {
            let id = one_line(&p.id);
            text.push_str(&format!(
                "profile.{id}.name={}\nprofile.{id}.left={}\nprofile.{id}.right={}\nprofile.{id}.offset_ms={}\nprofile.{id}.vol_left={}\nprofile.{id}.vol_right={}\nprofile.{id}.mono={}\n",
                one_line(&p.name),
                one_line(&p.left),
                one_line(&p.right),
                p.offset_ms,
                p.vol_left,
                p.vol_right,
                p.mono,
            ));
            if let Some(le) = p.offset_le_ms {
                text.push_str(&format!("profile.{id}.offset_le_ms={le}\n"));
            }
        }
        text
    }

    /// Settings with the live calibration taken from `ctl` and defaults for the rest.
    pub fn from_ctl(ctl: &Ctl) -> Self {
        let mut s = Self::default();
        s.update_from_ctl(ctl);
        s
    }

    /// Copies the live calibration (delays, mono, volumes) from `ctl`, leaving
    /// the device choices alone. The active profile follows. A `ctl` without an
    /// LE Audio delay does not erase a stored one.
    pub fn update_from_ctl(&mut self, ctl: &Ctl) {
        self.offset_ms = ctl.offset_ms.load(Relaxed);
        let le = ctl.offset_le_ms.load(Relaxed);
        if le != Ctl::NO_LE_OFFSET {
            self.offset_le_ms = Some(le);
        }
        self.mono = ctl.mono.load(Relaxed);
        self.vol = [ctl.vol[0].load(Relaxed), ctl.vol[1].load(Relaxed)];
        self.sync_active_calibration();
    }

    pub fn apply(&self, ctl: &Ctl) {
        ctl.offset_ms.store(self.offset_ms.clamp(-1000, 1000), Relaxed);
        let le = self.offset_le_ms.map_or(Ctl::NO_LE_OFFSET, |ms| ms.clamp(-1000, 1000));
        ctl.offset_le_ms.store(le, Relaxed);
        ctl.mono.store(self.mono, Relaxed);
        ctl.vol[0].store(self.vol[0].clamp(0, 200), Relaxed);
        ctl.vol[1].store(self.vol[1].clamp(0, 200), Relaxed);
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Err(e) = write_atomic(&p, &self.to_text()) {
            eprintln!("ayarlar kaydedilemedi ({}): {e}", p.display());
        }
    }
}

/// Writes `text` to `path` via a sibling temp file and rename so a crash or
/// power loss mid-write cannot leave an empty settings file behind.
fn write_atomic(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("txt.tmp");
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_busy_or_damaged_is_not_a_first_launch() {
        use std::io::{Error, ErrorKind};
        let tries = std::cell::Cell::new(0);
        let busy_at_first = || {
            tries.set(tries.get() + 1);
            if tries.get() < 3 {
                Err(Error::from(ErrorKind::PermissionDenied))
            } else {
                Ok(b"offset_ms=185\ndevice_a=\xff\n".to_vec())
            }
        };
        let text = read_text(busy_at_first).unwrap();
        assert_eq!(Settings::parse(&text).offset_ms, 185);
        assert_eq!(read_text(|| Err(Error::from(ErrorKind::NotFound))), None);
    }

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
            le_low_latency: false,
            lip_sync_bridge: true,
            tray_live: false,
            tray_notes: false,
            language: Language::English,
            offset_le_ms: Some(-25),
            enabled: false,
            locked: true,
            ..Settings::default()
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
        assert_eq!(s.offset_le_ms, None);
        assert!(s.le_low_latency, "a file without the key means on");
        assert!(!s.lip_sync_bridge, "a file without the key means off: no port opens unasked");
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
        let s = Settings::parse_with(
            "device_src=BlackHole\ndevice_a=\ndevice_b=\nmanage_default_device=maybe\n\u{feff}junk\n",
            Settings { a: "Wired".into(), b: "Aid".into(), ..Settings::default() },
        );
        assert_eq!(s.src, "BlackHole");
        assert_eq!(s.a, "Wired", "empty A needle is ignored");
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
    // ---- profiles ----

    fn two_profiles() -> Settings {
        let mut s = Settings {
            src: "Realtek".into(),
            profiles: vec![
                Profile { offset_ms: 195, mono: false, vol_left: 90, vol_right: 110, ..Profile::new("p1", "EV", "Phonak", "EarPods") },
                Profile { offset_ms: -40, ..Profile::new("p2", "SALON", "JBL", "") },
            ],
            active_profile: Some("p2".into()),
            ..Settings::default()
        };
        s.copy_active_to_live();
        s
    }

    #[test]
    fn profiles_round_trip_and_the_plain_keys_mirror_the_active_one() {
        let s = two_profiles();
        let text = s.to_text();
        assert_eq!(Settings::parse(&text), s);
        // An older build reads only these keys: they hold the active profile (p2).
        assert!(text.contains("offset_ms=-40
"));
        assert!(text.contains("device_b=JBL
"));
        assert!(text.contains("active_profile=p2
"));
        assert!(text.contains("profile.p1.name=EV
"));
        assert!(text.contains("profile.p1.vol_right=110
"));
        assert!(text.contains("profile.p1.mono=false
"));
    }

    #[test]
    fn unknown_and_malformed_keys_are_ignored() {
        // The catch-all arm is also what a build from before profiles does with
        // every profile key.
        let s = Settings::parse("future_key=1
profile.=x
profile.p1=y
active_profile=
offset_ms=33
");
        assert_eq!(s.offset_ms, 33);
        assert_eq!(s.vol, [100, 100]);
        assert_eq!(s.active_profile, None, "an active id without profiles means nothing");
        assert!(s.profiles.is_empty());
    }

    #[test]
    fn the_active_profile_wins_over_the_plain_keys() {
        let s = Settings::parse("offset_ms=1
device_a=Old
active_profile=p1
profile.p1.offset_ms=77
profile.p1.right=New
profile.p1.left=
profile.p1.vol_left=60
");
        assert_eq!((s.offset_ms, s.a.as_str(), s.b.as_str(), s.vol), (77, "New", "", [100, 60]));
        assert_eq!(s.profiles[0].name, "Profil 1", "no name: the numbered default");
    }

    #[test]
    fn unknown_or_missing_active_id_falls_back_to_the_first_profile() {
        let s = Settings::parse("active_profile=nope
profile.a.name=A
profile.b.name=B
");
        assert_eq!(s.active_profile.as_deref(), Some("a"));
        let s = Settings::parse("profile.b.name=B
profile.a.name=A
");
        assert_eq!(s.active_profile.as_deref(), Some("b"), "file order, not id order");
        // An active id without any profile means nothing.
        assert_eq!(Settings::parse("active_profile=p1
").active_profile, None);
    }

    #[test]
    fn damaged_profile_values_keep_the_profile_defaults_and_extra_profiles_are_dropped() {
        let s = Settings::parse("profile.p1.offset_ms=abc
profile.p1.mono=maybe
profile.p1.vol_left=x
");
        let p = &s.profiles[0];
        assert_eq!((p.offset_ms, p.mono, p.vol_left, p.vol_right), (0, true, 100, 100));
        let many: String = (0..12).map(|i| format!("profile.p{i}.name=N{i}
")).collect();
        assert_eq!(Settings::parse(&many).profiles.len(), MAX_PROFILES);
    }

    #[test]
    fn profile_names_are_flattened_and_capped_when_stored() {
        let s = Settings { profiles: vec![Profile::new("p1", "a
b", "", "x")], active_profile: Some("p1".into()), ..Settings::default() };
        let back = Settings::parse(&s.to_text());
        assert_eq!(back.profiles[0].name, "a b");
        let long = format!("profile.p1.name={}
", "x".repeat(40));
        assert_eq!(Settings::parse(&long).profiles[0].name.chars().count(), MAX_PROFILE_NAME);
    }

    #[test]
    fn an_existing_file_without_profiles_gets_profil_1_from_its_current_values() {
        let text = "offset_ms=185
mono=false
vol_a=90
vol_b=110
device_a=EarPods
device_b=Phonak
";
        let s = Settings::from_file_text(Some(text), Settings::default());
        assert_eq!(s.profiles.len(), 1);
        let p = &s.profiles[0];
        assert_eq!((p.id.as_str(), p.name.as_str(), p.left.as_str(), p.right.as_str()), ("p1", "Profil 1", "Phonak", "EarPods"));
        assert_eq!((p.offset_ms, p.mono, p.vol_left, p.vol_right), (185, false, 110, 90), "left = B, right = A");
        assert_eq!(s.active_profile.as_deref(), Some("p1"));
        // Saving and loading again does not add a second one.
        assert_eq!(Settings::from_file_text(Some(&s.to_text()), Settings::default()), s);
    }

    #[test]
    fn a_new_installation_names_no_device_of_the_authors() {
        let s = Settings::default();
        if cfg!(target_os = "macos") {
            assert_eq!((s.src.as_str(), s.a.as_str(), s.b.as_str()), ("BlackHole", "External Headphones", ""));
        } else {
            assert_eq!((s.src.as_str(), s.a.as_str(), s.b.as_str()), ("", "", ""));
        }
    }

    #[test]
    fn a_missing_file_is_a_first_launch_even_though_the_defaults_name_devices() {
        let base = Settings { manage_default_device: true, a: "EarPods".into(), b: "Phonak".into(), ..Settings::default() };
        let s = Settings::from_file_text(None, base.clone());
        assert!(s.profiles.is_empty());
        assert_eq!(s.active_profile, None);
        assert_eq!(s, base);
    }

    #[test]
    fn nothing_to_migrate_without_a_device() {
        let mut s = Settings { a: String::new(), b: "  ".into(), ..Settings::default() };
        s.migrate_legacy();
        assert!(s.profiles.is_empty());
    }

    #[test]
    fn activating_copies_the_profile_to_the_live_fields() {
        let mut s = two_profiles();
        assert!(s.activate("p1"));
        assert_eq!((s.offset_ms, s.mono, s.vol), (195, false, [110, 90]));
        assert_eq!((s.a.as_str(), s.b.as_str()), ("EarPods", "Phonak"));
        assert_eq!(s.active_profile.as_deref(), Some("p1"));
        let before = s.clone();
        assert!(!s.activate("nope"));
        assert_eq!(s, before);
    }

    #[test]
    fn live_changes_update_only_the_active_profile() {
        let mut s = two_profiles();
        s.offset_ms = 12;
        s.vol = [70, 80];
        s.mono = false;
        s.sync_active_calibration();
        let (p1, p2) = (&s.profiles[0], &s.profiles[1]);
        assert_eq!((p1.offset_ms, p1.vol_right), (195, 110), "p1 is untouched");
        assert_eq!((p2.offset_ms, p2.vol_right, p2.vol_left, p2.mono), (12, 70, 80, false));
        s.a = "Wired".into();
        s.b = "Aid".into();
        s.sync_active_devices();
        assert_eq!((s.profiles[1].right.as_str(), s.profiles[1].left.as_str()), ("Wired", "Aid"));
        assert_eq!(s.profiles[0].left, "Phonak");
    }

    #[test]
    fn the_le_delay_is_written_only_when_set_and_damaged_values_are_ignored() {
        assert!(!two_profiles().to_text().contains("offset_le_ms"));
        assert_eq!(Settings::parse("offset_le_ms=abc").offset_le_ms, None);
        assert_eq!(Settings::parse("offset_le_ms=30").offset_le_ms, Some(30));
        assert_eq!(Settings::parse("profile.p1.offset_le_ms=x").profiles[0].offset_le_ms, None);
        assert!(!Settings::parse("le_low_latency=false").le_low_latency);
        assert!(Settings::parse("le_low_latency=maybe").le_low_latency);

        let mut s = two_profiles();
        s.set_offset(30, true);
        let text = s.to_text();
        assert!(text.contains("offset_le_ms=30\n"));
        assert!(text.contains("profile.p2.offset_le_ms=30\n"));
        assert!(!text.contains("profile.p1.offset_le_ms"));
        assert_eq!(Settings::parse(&text), s);
    }

    #[test]
    fn each_transport_keeps_its_own_delay() {
        let mut s = two_profiles();
        assert_eq!((s.effective_offset(false), s.effective_offset(true)), (-40, -40), "LE not calibrated yet");
        s.set_offset(25, true);
        assert_eq!((s.offset_ms, s.offset_le_ms), (-40, Some(25)));
        assert_eq!((s.effective_offset(false), s.effective_offset(true)), (-40, 25));
        s.set_offset(-35, false);
        assert_eq!((s.offset_ms, s.offset_le_ms), (-35, Some(25)));
        assert_eq!((s.profiles[1].offset_ms, s.profiles[1].offset_le_ms), (-35, Some(25)));
        assert_eq!((s.profiles[0].offset_ms, s.profiles[0].offset_le_ms), (195, None), "p1 is untouched");
    }

    #[test]
    fn the_le_delay_follows_the_profile_and_migration() {
        let mut s = two_profiles();
        s.set_offset(25, true);
        assert!(s.activate("p1"));
        assert_eq!(s.offset_le_ms, None, "p1 has none");
        assert!(s.activate("p2"));
        assert_eq!(s.offset_le_ms, Some(25));
        let old = Settings::from_file_text(Some("offset_ms=185\noffset_le_ms=45\ndevice_a=EarPods\n"), Settings::default());
        assert_eq!((old.profiles[0].offset_ms, old.profiles[0].offset_le_ms), (185, Some(45)));
    }

    #[test]
    fn the_le_delay_travels_through_the_controls_without_touching_classic() {
        let ctl = Ctl::default();
        let mut s = two_profiles();
        s.apply(&ctl);
        assert_eq!(ctl.offset_le_ms.load(Relaxed), Ctl::NO_LE_OFFSET);
        ctl.le_active.store(true, Relaxed);
        ctl.set_effective_offset_ms(35);
        s.update_from_ctl(&ctl);
        assert_eq!((s.profiles[1].offset_ms, s.profiles[1].offset_le_ms), (-40, Some(35)));
        // Controls that never had an LE delay do not erase the stored one.
        s.update_from_ctl(&Ctl::default());
        assert_eq!(s.offset_le_ms, Some(35));
        s.offset_le_ms = Some(5000);
        s.apply(&ctl);
        assert_eq!(ctl.offset_le_ms.load(Relaxed), 1000);
    }

    #[test]
    fn update_from_ctl_updates_the_active_profile() {
        let ctl = Ctl::default();
        ctl.offset_ms.store(99, Relaxed);
        let mut s = two_profiles();
        s.update_from_ctl(&ctl);
        assert_eq!(s.profiles[1].offset_ms, 99);
        assert_eq!(s.profiles[0].offset_ms, 195);
    }

    #[test]
    fn atomic_write_creates_and_replaces_without_leaving_temp_file() {
        let dir = std::env::temp_dir().join(format!("duoear-settings-test-{}", std::process::id()));
        let file = dir.join("settings.txt");
        write_atomic(&file, "offset_ms=10\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "offset_ms=10\n");
        write_atomic(&file, "offset_ms=20\n").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "offset_ms=20\n");
        assert!(!file.with_extension("txt.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
