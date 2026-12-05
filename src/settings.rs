//! Calibration that survives restarts, key=value lines in settings.txt:
//! %APPDATA%\duoear on Windows, ~/Library/Application Support/duoear on macOS.

use crate::engine::Ctl;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;

#[derive(Debug, PartialEq)]
pub struct Settings {
    pub offset_ms: i32,
    pub mono: bool,
    pub vol: [i32; 2],
}

impl Default for Settings {
    fn default() -> Self {
        Self { offset_ms: 0, mono: true, vol: [100, 100] }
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

fn path() -> Option<PathBuf> {
    Some(config_dir()?.join("duoear").join("settings.txt"))
}

pub fn load() -> Settings {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|text| Settings::parse(&text))
        .unwrap_or_default()
}

impl Settings {
    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "offset_ms" => s.offset_ms = value.parse().unwrap_or(s.offset_ms),
                "mono" => s.mono = value.parse().unwrap_or(s.mono),
                "vol_a" => s.vol[0] = value.parse().unwrap_or(s.vol[0]),
                "vol_b" => s.vol[1] = value.parse().unwrap_or(s.vol[1]),
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "offset_ms={}\nmono={}\nvol_a={}\nvol_b={}\n",
            self.offset_ms, self.mono, self.vol[0], self.vol[1]
        )
    }

    pub fn from_ctl(ctl: &Ctl) -> Self {
        Self {
            offset_ms: ctl.offset_ms.load(Relaxed),
            mono: ctl.mono.load(Relaxed),
            vol: [ctl.vol[0].load(Relaxed), ctl.vol[1].load(Relaxed)],
        }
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
        let s = Settings { offset_ms: 185, mono: false, vol: [80, 130] };
        assert_eq!(Settings::parse(&s.to_text()), s);
    }

    #[test]
    fn bad_lines_fall_back_to_defaults() {
        let s = Settings::parse("offset_ms=abc\nnonsense\nvol_b=70\n");
        assert_eq!(s, Settings { offset_ms: 0, mono: true, vol: [100, 70] });
    }
}
