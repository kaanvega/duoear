//! Optional plain-text event log (`--log`), written to the settings directory.
//! Used to check the tray, hotkey and window plumbing without seeing the screen.

use std::fs::File;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Log {
    file: Mutex<File>,
    start: Instant,
}

static LOG: OnceLock<Log> = OnceLock::new();

/// Opens (and truncates) `duoear-gui.log`. Without this call [`event`] does nothing.
pub fn enable() {
    let Some(dir) = duoear::settings::data_dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(file) = File::create(dir.join("duoear-gui.log")) {
        let _ = LOG.set(Log { file: Mutex::new(file), start: Instant::now() });
    }
}

/// Appends one line, prefixed with seconds since the log was opened.
pub fn event(text: &str) {
    if let Some(l) = LOG.get() {
        if let Ok(mut f) = l.file.lock() {
            let _ = writeln!(f, "[{:8.3}] {text}", l.start.elapsed().as_secs_f64());
        }
    }
}
