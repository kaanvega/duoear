//! Local loopback HTTP bridge (`127.0.0.1:41920`) for the DuoEar Lip-Sync
//! browser extension (and external players).
//!
//! Privacy: binds strictly to `127.0.0.1` and intentionally omits
//! `Access-Control-Allow-Origin` headers so arbitrary websites cannot probe or
//! fingerprint DuoEar; browser extensions with `host_permissions` on
//! `http://127.0.0.1:41920/*` fetch it from their background service worker.
//! Requests must also name this address in `Host`: a website that points its
//! own domain at 127.0.0.1 (DNS rebinding) is refused.
//!
//! Endpoints:
//! - `GET /status` — returns the current snapshot as JSON immediately.
//! - `GET /status?since=<seq>[&timeout=<secs>]` — long-polls until `seq`
//!   advances, the timeout elapses (default 25 s, clamped 1..=25), or the
//!   server shuts down.

use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Default loopback TCP port used by the browser extension.
pub const DEFAULT_PORT: u16 = 41920;
const DEFAULT_WAIT_SECS: u64 = 25;
const MAX_WAIT_SECS: u64 = 25;
const MAX_CLIENTS: usize = 16;
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Longest request that is read; the extension sends well under 2 KB.
const MAX_REQUEST_BYTES: u64 = 16 * 1024;

/// Current DuoEar synchronization state shared with lip-sync clients.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeSnapshot {
    pub enabled: bool,
    /// Both ears are playing, so the delay offset is actively applied.
    pub synced: bool,
    /// Calibrated ear-to-ear offset in effect (ms).
    pub offset_ms: i32,
    /// Current shared safety cushion (ms, rounded to 0.1 ms).
    pub cushion_ms: f64,
    /// Total audio delay that video should match (ms); 0 when off or unsynced.
    pub video_delay_ms: i32,
    pub le_active: bool,
    pub profile: Option<String>,
}

impl Default for BridgeSnapshot {
    fn default() -> Self {
        Self {
            enabled: false,
            synced: false,
            offset_ms: 0,
            cushion_ms: 20.0,
            video_delay_ms: 0,
            le_active: false,
            profile: None,
        }
    }
}

impl BridgeSnapshot {
    /// Computes the snapshot from live DuoEar state.
    pub fn from_live(
        enabled: bool,
        a_active: bool,
        b_active: bool,
        offset_ms: i32,
        cushion_ms: f64,
        le_active: bool,
        profile: Option<String>,
    ) -> Self {
        let cushion_ms = (cushion_ms.max(0.0) * 10.0).round() / 10.0;
        let synced = enabled && a_active && b_active;
        let video_delay_ms = if synced {
            (f64::from(offset_ms.abs()) + cushion_ms).round() as i32
        } else {
            0
        };
        Self { enabled, synced, offset_ms, cushion_ms, video_delay_ms, le_active, profile }
    }

    fn to_json(&self, seq: u64) -> String {
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "seq": seq,
            "enabled": self.enabled,
            "synced": self.synced,
            "offset_ms": self.offset_ms,
            "cushion_ms": self.cushion_ms,
            "video_delay_ms": self.video_delay_ms,
            "le_active": self.le_active,
            "profile": self.profile,
        })
        .to_string()
    }
}

struct SharedState {
    seq: u64,
    snapshot: BridgeSnapshot,
    shutdown: bool,
}

/// Running loopback HTTP server. Dropping it closes the socket and wakes any
/// waiting long-poll requests.
pub struct BridgeServer {
    port: u16,
    state: Arc<(Mutex<SharedState>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl BridgeServer {
    /// Starts listening on `127.0.0.1:<port>`. Pass `0` to let the OS choose
    /// an ephemeral port (for tests).
    pub fn start(port: u16) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("bridge bind 127.0.0.1:{port} failed: {e}"))?;
        let actual_port = listener
            .local_addr()
            .map_err(|e| format!("bridge local_addr failed: {e}"))?
            .port();
        let state = Arc::new((
            Mutex::new(SharedState { seq: 1, snapshot: BridgeSnapshot::default(), shutdown: false }),
            Condvar::new(),
        ));
        let active_clients = Arc::new(AtomicUsize::new(0));
        let thread_state = state.clone();
        let handle = std::thread::Builder::new()
            .name("duoear-bridge".into())
            .spawn(move || accept_loop(listener, thread_state, active_clients))
            .map_err(|e| format!("bridge thread failed: {e}"))?;
        Ok(Self { port: actual_port, state, handle: Some(handle) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Publishes a new snapshot if anything changed and wakes waiting clients.
    pub fn update(&self, snapshot: BridgeSnapshot) {
        let (lock, cvar) = &*self.state;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        if s.snapshot != snapshot {
            s.snapshot = snapshot;
            s.seq = s.seq.saturating_add(1);
            cvar.notify_all();
        }
    }
}

impl Drop for BridgeServer {
    fn drop(&mut self) {
        {
            let (lock, cvar) = &*self.state;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            s.shutdown = true;
            cvar.notify_all();
        }
        // Unblock `listener.accept()` immediately.
        let _ = TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], self.port)),
            Duration::from_millis(200),
        );
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct ClientGuard(Arc<AtomicUsize>);
impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

fn accept_loop(
    listener: TcpListener,
    state: Arc<(Mutex<SharedState>, Condvar)>,
    active_clients: Arc<AtomicUsize>,
) {
    for incoming in listener.incoming() {
        let shutdown = state.0.lock().unwrap_or_else(|e| e.into_inner()).shutdown;
        if shutdown {
            break;
        }
        let Ok(stream) = incoming else {
            continue;
        };
        // Reject excess concurrent connections so stalled clients cannot pile up threads.
        let prev = active_clients.fetch_add(1, Relaxed);
        if prev >= MAX_CLIENTS {
            active_clients.fetch_sub(1, Relaxed);
            let _ = write_response(stream, "503 Service Unavailable", "text/plain", "busy");
            continue;
        }
        let guard = ClientGuard(active_clients.clone());
        let st = state.clone();
        let _ = std::thread::Builder::new().name("duoear-bridge-req".into()).spawn(move || {
            let _guard = guard;
            handle_client(stream, &st);
        });
    }
}

fn handle_client(stream: TcpStream, state: &(Mutex<SharedState>, Condvar)) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let mut request_line = String::new();
    let mut local = false;
    {
        let mut reader = BufReader::new((&stream).take(MAX_REQUEST_BYTES));
        if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
            return;
        }
        // Drain remaining request headers (capped so a rogue sender cannot stall us).
        let mut line = String::new();
        for _ in 0..64 {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if line == "\r\n" || line == "\n" => break,
                Ok(_) => local |= names_loopback(&line),
            }
        }
    }
    if !local {
        let _ = write_response(stream, "403 Forbidden", "text/plain", "forbidden");
        return;
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" {
        let _ = write_response(stream, "405 Method Not Allowed", "text/plain", "method not allowed");
        return;
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != "/status" {
        let _ = write_response(stream, "404 Not Found", "text/plain", "not found");
        return;
    }

    let (since, wait_secs) = parse_query(query);
    let body = {
        let (lock, cvar) = state;
        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(seen) = since {
            let deadline = Instant::now() + Duration::from_secs(wait_secs);
            while !s.shutdown && s.seq == seen {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                let (next, res) = cvar.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner());
                s = next;
                if res.timed_out() {
                    break;
                }
            }
        }
        s.snapshot.to_json(s.seq)
    };
    let _ = write_response(stream, "200 OK", "application/json; charset=utf-8", &body);
}

/// Whether a header line is a `Host` that names this machine's loopback address.
fn names_loopback(header: &str) -> bool {
    let Some((name, value)) = header.split_once(':') else {
        return false;
    };
    let value = value.trim();
    let host = value.rsplit_once(':').map_or(value, |(host, _port)| host);
    name.eq_ignore_ascii_case("host") && (host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost"))
}

fn parse_query(query: &str) -> (Option<u64>, u64) {
    let mut since = None;
    let mut timeout = DEFAULT_WAIT_SECS;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "since" => since = v.parse().ok(),
                "timeout" => {
                    if let Ok(t) = v.parse::<u64>() {
                        timeout = t.clamp(1, MAX_WAIT_SECS);
                    }
                }
                _ => {}
            }
        }
    }
    (since, timeout)
}

fn write_response(mut stream: TcpStream, status: &str, content_type: &str, body: &str) -> std::io::Result<()> {
    // Intentionally omit Access-Control-Allow-Origin so arbitrary websites
    // cannot probe or fingerprint this local accessibility service.
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(resp.as_bytes())?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_get(port: u16, target: &str) -> String {
        http_get_as(port, target, "Host: 127.0.0.1\r\n")
    }

    fn http_get_as(port: u16, target: &str, host: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!("GET {target} HTTP/1.1\r\n{host}Connection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).unwrap();
        let mut buf = String::new();
        stream.read_to_string(&mut buf).unwrap();
        buf
    }

    #[test]
    fn snapshot_computes_video_delay_only_when_enabled_and_both_ears_play() {
        let s = BridgeSnapshot::from_live(true, true, true, 185, 13.5, false, Some("Ev".into()));
        assert!(s.synced);
        assert_eq!(s.video_delay_ms, 199);

        let neg = BridgeSnapshot::from_live(true, true, true, -40, 6.2, true, None);
        assert!(neg.synced);
        assert_eq!(neg.video_delay_ms, 46);

        let one_ear = BridgeSnapshot::from_live(true, true, false, 185, 13.5, false, None);
        assert!(!one_ear.synced);
        assert_eq!(one_ear.video_delay_ms, 0);

        let off = BridgeSnapshot::from_live(false, true, true, 185, 13.5, false, None);
        assert!(!off.synced);
        assert_eq!(off.video_delay_ms, 0);
    }

    #[test]
    fn status_endpoint_serves_json_without_wildcard_cors_and_handles_404() {
        let srv = BridgeServer::start(0).unwrap();
        srv.update(BridgeSnapshot::from_live(true, true, true, 180, 13.5, false, Some("Ev".into())));

        let resp = http_get(srv.port(), "/status");
        assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "{resp}");
        assert!(!resp.to_ascii_lowercase().contains("access-control-allow-origin"), "no wildcard CORS");
        let (_, body) = resp.split_once("\r\n\r\n").unwrap();
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["enabled"], true);
        assert_eq!(v["synced"], true);
        assert_eq!(v["offset_ms"], 180);
        assert_eq!(v["cushion_ms"], 13.5);
        assert_eq!(v["video_delay_ms"], 194);
        assert_eq!(v["profile"], "Ev");

        let miss = http_get(srv.port(), "/other");
        assert!(miss.starts_with("HTTP/1.1 404 Not Found\r\n"));
    }

    #[test]
    fn only_requests_that_name_the_loopback_address_are_answered() {
        let srv = BridgeServer::start(0).unwrap();
        for host in ["Host: 127.0.0.1:41920\r\n", "host: localhost:41920\r\n", "Host: localhost\r\n"] {
            assert!(http_get_as(srv.port(), "/status", host).starts_with("HTTP/1.1 200 OK\r\n"), "{host}");
        }
        for host in ["", "Host: evil.example:41920\r\n", "Host: 127.0.0.1.evil.example\r\n", "X-Host: 127.0.0.1\r\n"] {
            let resp = http_get_as(srv.port(), "/status", host);
            assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{host}: {resp}");
            assert!(!resp.contains("offset_ms"));
        }
    }

    #[test]
    fn long_poll_wakes_immediately_on_update() {
        let srv = Arc::new(BridgeServer::start(0).unwrap());
        let port = srv.port();
        let initial = http_get(port, "/status");
        let (_, body) = initial.split_once("\r\n\r\n").unwrap();
        let seq = serde_json::from_str::<serde_json::Value>(body).unwrap()["seq"].as_u64().unwrap();

        let started = Instant::now();
        let poller = std::thread::spawn(move || http_get(port, &format!("/status?since={seq}&timeout=5")));
        std::thread::sleep(Duration::from_millis(60));
        srv.update(BridgeSnapshot::from_live(true, true, true, 210, 10.0, false, None));

        let resp = poller.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(2), "long-poll must wake quickly");
        let (_, body) = resp.split_once("\r\n\r\n").unwrap();
        let v: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["seq"].as_u64().unwrap(), seq + 1);
        assert_eq!(v["video_delay_ms"], 220);
    }
}
