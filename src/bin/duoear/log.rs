//! Event log. The last [`KEPT`] events are always held in memory for the
//! problem report; with `--log` they also go to a plain-text file in the
//! settings directory, used to check the tray, hotkey and window plumbing
//! without seeing the screen. Lines are English only.

use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// How many events stay in memory.
const KEPT: usize = 200;

static START: OnceLock<Instant> = OnceLock::new();
static FILE: OnceLock<Mutex<File>> = OnceLock::new();
static RECENT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Opens (and truncates) `duoear-gui.log`.
pub fn enable() {
    let Some(dir) = duoear::settings::data_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(file) = File::create(dir.join("duoear-gui.log")) {
        let _ = FILE.set(Mutex::new(file));
    }
}

/// Appends one line, prefixed with seconds since the first one.
pub fn event(text: &str) {
    let line = format!("[{:8.3}] {text}", START.get_or_init(Instant::now).elapsed().as_secs_f64());
    if let Some(Ok(mut f)) = FILE.get().map(Mutex::lock) {
        let _ = writeln!(f, "{line}");
    }
    keep(&mut RECENT.lock().unwrap_or_else(|e| e.into_inner()), line, KEPT);
}

fn keep(lines: &mut VecDeque<String>, line: String, most: usize) {
    lines.push_back(line);
    while lines.len() > most {
        lines.pop_front();
    }
}

/// The events held in memory, oldest first.
pub fn recent() -> Vec<String> {
    RECENT.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_lines_are_kept() {
        let mut lines = VecDeque::new();
        for i in 0..5 {
            keep(&mut lines, i.to_string(), 3);
        }
        assert_eq!(lines, ["2", "3", "4"]);
    }
}
