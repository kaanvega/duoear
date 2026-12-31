//! A record of the Bluetooth delays, `delays.csv` in the settings directory:
//! the delay seems to differ from connection to connection, and nobody has
//! measured by how much. [`Tracker`] decides what is worth a row (pure);
//! [`DelayLog`] writes it from its own thread, so the UI never waits for the
//! disk and quitting loses nothing.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A changed delay is written once it has not moved for this long.
pub const REST: Duration = Duration::from_secs(5);
/// Rows kept in the file.
const KEEP: usize = 500;
/// Connections whose value is shown as "recent".
const RECENT: usize = 5;
const HEADER: &str = "time,device,link,delay_ms,how";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Classic,
    Le,
}

impl Link {
    fn word(self) -> &'static str {
        match self {
            Link::Classic => "classic",
            Link::Le => "le",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    Connected,
    Changed,
    Confirmed,
}

impl How {
    fn word(self) -> &'static str {
        match self {
            How::Connected => "connected",
            How::Changed => "changed",
            How::Confirmed => "confirmed",
        }
    }
}

/// A Bluetooth ear that plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playing {
    pub device: String,
    pub link: Link,
}

/// A row to be, without its time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub device: String,
    pub link: Link,
    pub delay: i32,
    pub how: How,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub time: String,
    pub device: String,
    pub link: Link,
    pub delay: i32,
    pub how: How,
}

/// One look at the shared state.
pub struct Seen<'a> {
    /// Per backend index.
    pub ears: [Option<Playing>; 2],
    /// The delay in effect.
    pub delay: i32,
    /// Counts the changes the user made to the delay; a delay that differs for
    /// any other reason (profile, LE Audio) is not a change.
    pub edits: u64,
    pub profile: Option<&'a str>,
    pub now: Instant,
}

struct Connection {
    ear: Playing,
    /// A changed delay not yet written, and when it last moved.
    pending: Option<(i32, Instant)>,
}

impl Connection {
    fn event(&self, delay: i32, how: How) -> Event {
        Event { device: self.ear.device.clone(), link: self.ear.link, delay, how }
    }

    fn flush(&mut self, out: &mut Vec<Event>) {
        if let Some((delay, _)) = self.pending.take() {
            out.push(self.event(delay, How::Changed));
        }
    }
}

/// Follows the Bluetooth ears from connection to connection.
#[derive(Default)]
pub struct Tracker {
    connections: [Option<Connection>; 2],
    edits: u64,
    profile: Option<String>,
}

impl Tracker {
    pub fn observe(&mut self, seen: &Seen) -> Vec<Event> {
        let mut out = Vec::new();
        let edited = seen.edits != self.edits;
        let switched = seen.profile != self.profile.as_deref();
        self.edits = seen.edits;
        self.profile = seen.profile.map(String::from);
        for (slot, ear) in self.connections.iter_mut().zip(&seen.ears) {
            if slot.as_ref().is_some_and(|c| Some(&c.ear) != ear.as_ref()) {
                if let Some(mut gone) = slot.take() {
                    gone.flush(&mut out);
                }
            }
            match slot {
                Some(c) => {
                    if switched {
                        // What the old profile's delay was changed to stands.
                        c.flush(&mut out);
                    } else if edited {
                        c.pending = Some((seen.delay, seen.now));
                    }
                    if c.pending.is_some_and(|(_, at)| seen.now.saturating_duration_since(at) >= REST) {
                        c.flush(&mut out);
                    }
                }
                None => {
                    if let Some(ear) = ear {
                        let c = Connection { ear: ear.clone(), pending: None };
                        out.push(c.event(seen.delay, How::Connected));
                        *slot = Some(c);
                    }
                }
            }
        }
        out
    }

    /// The user heard one tick with the ear `idx` at this delay.
    pub fn confirm(&mut self, idx: usize, delay: i32) -> Vec<Event> {
        let mut out = Vec::new();
        if let Some(c) = self.connections.get_mut(idx).and_then(Option::as_mut) {
            c.flush(&mut out);
            out.push(c.event(delay, How::Confirmed));
        }
        out
    }

    /// Ends every connection (quitting).
    pub fn finish(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        for slot in &mut self.connections {
            if let Some(mut c) = slot.take() {
                c.flush(&mut out);
            }
        }
        out
    }
}

fn line(row: &Row) -> String {
    let device = row.device.replace(['\r', '\n'], " ").replace('"', "\"\"");
    format!("{},\"{device}\",{},{},{}", row.time, row.link.word(), row.delay, row.how.word())
}

/// The fields of one CSV line, quotes undone. `None` for an unclosed quote.
fn fields(line: &str) -> Option<Vec<String>> {
    let mut out = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let field = out.last_mut()?;
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() => quoted = true,
            ',' if !quoted => out.push(String::new()),
            c => field.push(c),
        }
    }
    (!quoted).then_some(out)
}

fn parse_line(line: &str) -> Option<Row> {
    let fields = fields(line)?;
    let [time, device, link, delay, how] = fields.as_slice() else { return None };
    Some(Row {
        time: time.clone(),
        device: device.clone(),
        link: [Link::Classic, Link::Le].into_iter().find(|l| l.word() == link)?,
        delay: delay.trim().parse().ok()?,
        how: [How::Connected, How::Changed, How::Confirmed].into_iter().find(|h| h.word() == how.trim())?,
    })
}

/// The rows of a file; the header and damaged lines are skipped.
pub fn parse(text: &str) -> Vec<Row> {
    text.lines().filter_map(parse_line).collect()
}

/// Drops the oldest rows beyond [`KEEP`].
fn trim(rows: &mut Vec<Row>) {
    let extra = rows.len().saturating_sub(KEEP);
    rows.drain(..extra);
}

pub fn to_text(rows: &[Row]) -> String {
    let mut text = format!("{HEADER}\n");
    for row in rows {
        text.push_str(&line(row));
        text.push('\n');
    }
    text
}

/// The last value of each of the newest [`RECENT`] connections that have a
/// changed or confirmed row, newest first. A connection starts at its
/// `connected` row (or at the oldest row left of it).
pub fn recent(rows: &[Row]) -> Vec<i32> {
    let mut connections: Vec<Option<i32>> = Vec::new();
    let mut open: HashMap<&str, usize> = HashMap::new();
    for row in rows {
        let at = match open.get(row.device.as_str()) {
            Some(&at) if row.how != How::Connected => at,
            _ => {
                connections.push(None);
                open.insert(&row.device, connections.len() - 1);
                connections.len() - 1
            }
        };
        if row.how != How::Connected {
            connections[at] = Some(row.delay);
        }
    }
    connections.into_iter().rev().flatten().take(RECENT).collect()
}

/// Local time as `2026-12-31 21:40:05`.
fn local_time() -> String {
    #[cfg(windows)]
    {
        // SAFETY: takes nothing and only reads the clock.
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }
    #[cfg(not(windows))]
    {
        // `struct tm` as macOS and Linux lay it out.
        #[repr(C)]
        struct Tm {
            sec: i32,
            min: i32,
            hour: i32,
            mday: i32,
            mon: i32,
            year: i32,
            wday: i32,
            yday: i32,
            isdst: i32,
            gmtoff: std::ffi::c_long,
            zone: *const std::ffi::c_char,
        }
        extern "C" {
            fn localtime_r(time: *const std::ffi::c_long, result: *mut Tm) -> *mut Tm;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()) as std::ffi::c_long;
        // SAFETY: both pointers are valid for the call, and Tm matches the C layout.
        let t = unsafe {
            let mut t: Tm = std::mem::zeroed();
            localtime_r(&now, &mut t);
            t
        };
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.year + 1900, t.mon + 1, t.mday, t.hour, t.min, t.sec)
    }
}

/// The rows the file holds; a missing file has none. Another failure (a
/// spreadsheet holds it) is an error, so it is not overwritten.
fn read(path: &Path) -> io::Result<Vec<Row>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(parse(&String::from_utf8_lossy(&bytes))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn write(path: &Path, rows: &[Row]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("csv.tmp");
    let res = std::fs::write(&tmp, to_text(rows)).and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Adds `pending` to the file and returns all rows. When the file cannot be
/// read or written, `pending` is kept for the next time.
fn store(path: &Path, pending: &mut Vec<Row>) -> io::Result<Vec<Row>> {
    let mut rows = read(path)?;
    if !pending.is_empty() {
        rows.extend(pending.iter().cloned());
        trim(&mut rows);
        write(path, &rows)?;
        pending.clear();
    }
    Ok(rows)
}

/// The writer of `delays.csv`.
pub struct DelayLog {
    tx: Option<Sender<Vec<Row>>>,
    thread: Option<JoinHandle<()>>,
    recent: Arc<Mutex<Vec<i32>>>,
}

impl DelayLog {
    /// Without a `path` nothing is written. `changed` is called (on the writer
    /// thread) when [`DelayLog::recent`] has new values.
    pub fn open(path: Option<PathBuf>, changed: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Vec<Row>>();
        let shown = Arc::new(Mutex::new(Vec::new()));
        let publish_to = shown.clone();
        let thread = std::thread::Builder::new().name("duoear-delays".into()).spawn(move || {
            let Some(path) = path else { return };
            let mut pending = Vec::new();
            // The first round only reads what earlier runs left.
            let mut batch = Some(Vec::new());
            while let Some(rows) = batch {
                pending.extend(rows);
                match store(&path, &mut pending) {
                    Ok(all) => {
                        let values = recent(&all);
                        let mut shown = publish_to.lock().unwrap_or_else(|e| e.into_inner());
                        if *shown != values {
                            *shown = values;
                            drop(shown);
                            changed();
                        }
                    }
                    Err(e) => crate::log::event(&format!("delays: {e}")),
                }
                batch = rx.recv().ok();
            }
            if !pending.is_empty() {
                if let Err(e) = store(&path, &mut pending) {
                    crate::log::event(&format!("delays: {} rows lost: {e}", pending.len()));
                }
            }
        });
        Self { tx: Some(tx), thread: thread.ok(), recent: shown }
    }

    /// Stamps the events with the time of now and hands them to the writer.
    pub fn add(&self, events: Vec<Event>) {
        if events.is_empty() {
            return;
        }
        let time = local_time();
        let rows = events
            .into_iter()
            .map(|e| Row { time: time.clone(), device: e.device, link: e.link, delay: e.delay, how: e.how })
            .collect();
        if let Some(tx) = &self.tx {
            let _ = tx.send(rows);
        }
    }

    /// The values of the last connections, newest first.
    pub fn recent(&self) -> Vec<i32> {
        self.recent.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Waits until everything handed over is written.
    pub fn close(&mut self) {
        self.tx = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aid() -> Playing {
        Playing { device: "Kulaklıklar (Aid)".into(), link: Link::Classic }
    }

    fn seen(ear: Option<Playing>, delay: i32, edits: u64, profile: &'static str, at: Instant) -> Seen<'static> {
        Seen { ears: [None, ear], delay, edits, profile: Some(profile), now: at }
    }

    fn told(events: Vec<Event>) -> Vec<(How, i32)> {
        events.into_iter().map(|e| (e.how, e.delay)).collect()
    }

    #[test]
    fn a_connection_is_recorded_and_a_change_once_it_rests() {
        let t = Instant::now();
        let s = |sec| t + Duration::from_secs(sec);
        let mut tr = Tracker::default();
        assert_eq!(told(tr.observe(&seen(Some(aid()), 185, 0, "p1", s(0)))), [(How::Connected, 185)]);
        assert!(tr.observe(&seen(Some(aid()), 190, 1, "p1", s(1))).is_empty());
        assert!(tr.observe(&seen(Some(aid()), 195, 2, "p1", s(4))).is_empty(), "it moved again");
        assert!(tr.observe(&seen(Some(aid()), 195, 2, "p1", s(8))).is_empty());
        assert_eq!(told(tr.observe(&seen(Some(aid()), 195, 2, "p1", s(9)))), [(How::Changed, 195)]);
        assert!(tr.observe(&seen(Some(aid()), 195, 2, "p1", s(20))).is_empty(), "once");
    }

    #[test]
    fn an_unrested_change_is_written_when_the_connection_ends_or_on_quit() {
        let t = Instant::now();
        let mut tr = Tracker::default();
        tr.observe(&seen(Some(aid()), 185, 0, "p1", t));
        tr.observe(&seen(Some(aid()), 190, 1, "p1", t));
        // LE values take over once the ear is gone: the changed value stands.
        assert_eq!(told(tr.observe(&seen(None, 40, 1, "p1", t))), [(How::Changed, 190)]);
        assert_eq!(told(tr.observe(&seen(Some(aid()), 185, 1, "p1", t))), [(How::Connected, 185)]);
        tr.observe(&seen(Some(aid()), 200, 2, "p1", t));
        assert_eq!(told(tr.finish()), [(How::Changed, 200)]);
        assert!(tr.finish().is_empty());
    }

    #[test]
    fn a_delay_that_differs_by_itself_is_no_change() {
        let t = Instant::now();
        let mut tr = Tracker::default();
        tr.observe(&seen(Some(aid()), 185, 0, "p1", t));
        // Another profile, or LE Audio: nobody touched the delay.
        assert!(tr.observe(&seen(Some(aid()), 40, 0, "p2", t)).is_empty());
        assert!(tr.observe(&seen(Some(aid()), 60, 0, "p2", t + REST)).is_empty());
        assert!(tr.finish().is_empty());
        // A change of the old profile still counts when the profile changes.
        tr.observe(&seen(Some(aid()), 185, 0, "p2", t));
        tr.observe(&seen(Some(aid()), 190, 1, "p2", t));
        assert_eq!(told(tr.observe(&seen(Some(aid()), 40, 1, "p1", t))), [(How::Changed, 190)]);
        // Another link is another connection.
        let le = Playing { link: Link::Le, ..aid() };
        assert_eq!(told(tr.observe(&seen(Some(le), 30, 1, "p1", t))), [(How::Connected, 30)]);
    }

    #[test]
    fn a_confirmation_follows_the_change_it_confirms() {
        let t = Instant::now();
        let mut tr = Tracker::default();
        assert!(tr.confirm(1, 185).is_empty(), "nothing connected");
        tr.observe(&seen(Some(aid()), 185, 0, "p1", t));
        tr.observe(&seen(Some(aid()), 190, 1, "p1", t));
        assert_eq!(told(tr.confirm(1, 190)), [(How::Changed, 190), (How::Confirmed, 190)]);
        assert!(tr.confirm(0, 190).is_empty());
        assert!(tr.finish().is_empty());
    }

    fn row(device: &str, delay: i32, how: How) -> Row {
        Row { time: "2026-12-31 21:40:05".into(), device: device.into(), link: Link::Classic, delay, how }
    }

    #[test]
    fn the_file_quotes_names_and_skips_damaged_lines() {
        let rows = [row("Kulaklık, \"sol\" (Aid)", -20, How::Changed), Row { link: Link::Le, ..row("Aid", 185, How::Connected) }];
        let text = to_text(&rows);
        assert!(text.starts_with("time,device,link,delay_ms,how\n"), "{text}");
        assert!(text.contains("2026-12-31 21:40:05,\"Kulaklık, \"\"sol\"\" (Aid)\",classic,-20,changed\n"), "{text}");
        assert_eq!(parse(&text), rows);
        let damaged = "junk\n1,\"open,classic,1,changed\n1,a,classic,x,changed\n1,a,radio,1,changed\n1,a,le,1,guessed\n1,a,le,1\r\n1,a,le,7,confirmed\r\n";
        assert_eq!(parse(damaged), [Row { time: "1".into(), link: Link::Le, ..row("a", 7, How::Confirmed) }]);
    }

    #[test]
    fn only_the_newest_rows_are_kept() {
        let mut rows: Vec<Row> = (0..510).map(|i| row("a", i, How::Changed)).collect();
        trim(&mut rows);
        assert_eq!((rows.len(), rows[0].delay, rows[499].delay), (KEEP, 10, 509));
    }

    #[test]
    fn recent_is_the_last_value_of_each_connection_newest_first() {
        let c = |d| row(d, 100, How::Connected);
        let rows = [
            row("a", 150, How::Changed), // its connected row was trimmed off
            c("a"),
            row("a", 170, How::Changed),
            row("a", 175, How::Confirmed),
            c("a"), // nothing found in this one
            c("a"),
            c("b"),
            row("a", 180, How::Changed),
            row("b", 200, How::Confirmed),
        ];
        assert_eq!(recent(&rows), [200, 180, 175, 150]);
        let many: Vec<Row> = (0..8).flat_map(|i| [c("a"), row("a", i, How::Changed)]).collect();
        assert_eq!(recent(&many), [7, 6, 5, 4, 3]);
        assert!(recent(&[c("a")]).is_empty());
    }

    #[test]
    fn the_writer_keeps_every_row_and_reads_them_back() {
        let dir = std::env::temp_dir().join(format!("duoear-delays-test-{}", std::process::id()));
        let path = dir.join("delays.csv");
        let _ = std::fs::remove_dir_all(&dir);
        let event = |delay, how| Event { device: "Aid".into(), link: Link::Classic, delay, how };
        let mut log = DelayLog::open(Some(path.clone()), || {});
        log.add(vec![event(185, How::Connected)]);
        log.add(vec![event(190, How::Changed)]);
        log.close();
        assert_eq!(read(&path).unwrap().len(), 2);
        assert_eq!(log.recent(), [190]);
        assert_eq!(read(&path).unwrap()[0].time.len(), "2026-12-31 21:40:05".len());
        let mut again = DelayLog::open(Some(path), || {});
        again.close();
        assert_eq!(again.recent(), [190]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
