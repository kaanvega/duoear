//! The audio backend: a [`Session`] owns one dedicated audio thread that owns
//! every cpal stream (streams are never moved across threads), takes commands
//! over a channel, and keeps A, B and the sink healthy.
//!
//! System audio goes to an unused "sink" output device. We capture that sink and
//! replay it on two real outputs:
//!   A = wired headphone (right ear), delayed so it matches
//!   B = Bluetooth hearing aid (left ear), which is the slow one.
//!
//! A silent stream is kept open on the sink so capture never stalls; the test
//! tick is played into that same stream, so it travels the same path as all
//! other audio.
//!
//! Capture differs per platform:
//!   Windows: WASAPI loopback, an input stream built on the sink OUTPUT device.
//!   macOS:   the sink is BlackHole 2ch, which also shows up as an INPUT device;
//!            whatever is played to its output is recorded from its input.
//!
//! Hot-plug: device loss is noticed from stream error callbacks (which wake the
//! audio thread at once) and by re-enumerating devices about once per second.
//! A missing device never stops the session; it is reported in [`Status`] and
//! picked up again when it returns. While B is missing A plays with no added
//! delay, and the other way round (see `Ctl::a_active` / `Ctl::b_active`).
//!
//! Each output's transport (see `transport`) decides the rest: an LE Audio one
//! has its own delay (`Ctl::le_active`), no classic link check and, on Windows,
//! a low-latency game audio stream (see `wasapi_out`).

use crate::{t, tf};
use crate::bluetooth::{self, PairedDevice};
use crate::default_device::{self, DefaultGuard};
use crate::engine::{self, Ctl, Queue, Reader};
use crate::settings::Settings;
use crate::transport::{self, Transport, TransportCache};
use crate::{DEFAULT_A, DEFAULT_B, DEFAULT_SRC};
use anyhow::{bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DefaultStreamConfigError, Device, SampleFormat, Stream, StreamConfig, SupportedStreamConfig};
use std::collections::VecDeque;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How often devices are re-enumerated.
const RESCAN: Duration = Duration::from_secs(1);
/// Minimum gap between two rescans triggered by stream errors, so a stream that
/// fails the moment it is rebuilt cannot spin the audio thread.
const WAKE_GAP: Duration = Duration::from_millis(250);
/// How often the sink endpoint's mute is read (Windows).
const VOLUME_POLL: Duration = Duration::from_millis(100);

/// What one device is doing right now.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviceState {
    Playing,
    /// No matching device is present (yet).
    Missing,
    Error(String),
}

impl fmt::Display for DeviceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeviceState::Playing => f.write_str(&tf!("çalıyor", "playing")),
            DeviceState::Missing => f.write_str(&tf!("bağlı değil", "not connected")),
            DeviceState::Error(e) => f.write_str(&tf!("hata: {e}", "error: {e}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceStatus {
    /// The name needle this slot was configured with.
    pub needle: String,
    /// Full name of the device the needle resolved to, if any.
    pub name: Option<String>,
    pub state: DeviceState,
    /// How the device is attached, when Windows could tell.
    pub transport: Option<Transport>,
    /// The low-latency stream of an output: None when not wanted, else its
    /// engine period in microseconds, or why the ordinary stream is used.
    pub game_stream: Option<Result<u32, String>>,
}

impl DeviceStatus {
    fn new(needle: &str) -> Self {
        Self { needle: needle.into(), name: None, state: DeviceState::Missing, transport: None, game_stream: None }
    }
}

/// Snapshot of the session, from [`Session::status`].
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub sink: DeviceStatus,
    pub a: DeviceStatus,
    pub b: DeviceStatus,
    /// Windows: the sink is currently managed as the default output device
    /// (it will be handed back on stop). Always false elsewhere.
    pub default_device_managed: bool,
    /// Why default-device management failed, if it did.
    pub default_device_error: Option<String>,
}

impl Status {
    /// Either ear plays over LE Audio, so the LE Audio delay is the one in effect.
    pub fn le_active(&self) -> bool {
        [&self.a, &self.b].iter().any(|d| d.state == DeviceState::Playing && d.transport == Some(Transport::LeAudio))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionConfig {
    /// Name needles (case-insensitive substrings) of the sink, A (wired) and B (Bluetooth).
    pub src: String,
    pub a: String,
    pub b: String,
    /// Windows only: make the sink the default output while the session runs.
    pub manage_default_device: bool,
    /// Windows only: play LE Audio outputs on the low-latency stream.
    pub le_low_latency: bool,
    /// Testing: use the low-latency stream for both outputs, whatever they are.
    pub force_game_stream: bool,
    /// Calibration (offset, mono, volumes) applied to the controls before audio starts.
    pub initial: Option<Settings>,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            src: DEFAULT_SRC.into(),
            a: DEFAULT_A.into(),
            b: DEFAULT_B.into(),
            manage_default_device: false,
            le_low_latency: true,
            force_game_stream: false,
            initial: None,
        }
    }
}

impl From<&Settings> for SessionConfig {
    fn from(s: &Settings) -> Self {
        Self {
            src: s.src.clone(),
            a: s.a.clone(),
            b: s.b.clone(),
            manage_default_device: s.manage_default_device,
            le_low_latency: s.le_low_latency,
            force_game_stream: false,
            initial: Some(s.clone()),
        }
    }
}

/// Why managing the default output failed, as long as that still says something.
#[derive(Debug, Default)]
struct DefaultError {
    text: Option<String>,
    /// The default output could not be handed back: it stays reported after
    /// management is switched off.
    not_restored: bool,
}

impl DefaultError {
    /// The default output was to be handed back.
    fn restored(&mut self, result: Result<(), String>) {
        self.not_restored = result.is_err();
        self.text = result.err();
    }

    /// The sink was to be made the default output.
    fn engaged(&mut self, result: Result<(), String>) {
        self.not_restored = false;
        self.text = result.err();
    }

    /// Management is off: a failure to take the output over no longer matters.
    fn unmanaged(&mut self) {
        if !self.not_restored {
            self.text = None;
        }
    }
}

enum Cmd {
    SetDevices { src: String, a: String, b: String },
    SetManageDefault(bool),
    SetLeLowLatency(bool),
    /// A stream reported an error: look at the devices soon.
    Wake,
    Stop,
}

/// Handle to the audio backend. Dropping it stops the streams, restores the
/// default output device (if it was managed) and joins the audio thread.
pub struct Session {
    ctl: Arc<Ctl>,
    status: Arc<Mutex<Status>>,
    tx: Sender<Cmd>,
    handle: Option<JoinHandle<()>>,
}

impl Session {
    /// Starts the audio thread and returns once its first device scan is done
    /// (so [`Session::status`] is meaningful right away). Never fails: missing
    /// devices and stream errors are reported through the status.
    pub fn start(config: SessionConfig) -> Session {
        let ctl = Arc::new(Ctl::default());
        if let Some(s) = &config.initial {
            s.apply(&ctl);
        }
        let mut initial = Status {
            sink: DeviceStatus::new(&config.src),
            a: DeviceStatus::new(&config.a),
            b: DeviceStatus::new(&config.b),
            default_device_managed: false,
            default_device_error: None,
        };
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();

        let status = Arc::new(Mutex::new(initial.clone()));
        let (thread_ctl, thread_status, thread_tx) = (ctl.clone(), status.clone(), tx.clone());
        let spawned = std::thread::Builder::new().name("duoear-audio".into()).spawn(move || {
            audio_thread(config, thread_ctl, thread_status, thread_tx, rx, ready_tx);
        });
        let handle = match spawned {
            Ok(h) => {
                // The first scan builds streams, which can take a moment.
                let _ = ready_rx.recv_timeout(Duration::from_secs(15));
                Some(h)
            }
            Err(e) => {
                initial.sink.state = DeviceState::Error(tf!("ses iş parçacığı başlatılamadı: {e}", "could not start the audio thread: {e}"));
                *lock(&status) = initial;
                None
            }
        };
        Session { ctl, status, tx, handle }
    }

    /// The live controls (offset, mono, tick, volumes) and read-outs.
    pub fn ctl(&self) -> Arc<Ctl> {
        self.ctl.clone()
    }

    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }

    /// Changes the device name needles; streams are rebuilt on the audio thread.
    pub fn set_devices(&self, src: &str, a: &str, b: &str) {
        let _ = self.tx.send(Cmd::SetDevices { src: src.into(), a: a.into(), b: b.into() });
    }

    /// Turns default-output management on or off while running (Windows only).
    pub fn set_manage_default_device(&self, on: bool) {
        let _ = self.tx.send(Cmd::SetManageDefault(on));
    }

    /// Turns the low-latency stream for LE Audio outputs on or off while running
    /// (Windows only).
    pub fn set_le_low_latency(&self, on: bool) {
        let _ = self.tx.send(Cmd::SetLeLowLatency(on));
    }

    /// Stops the streams, restores the default device and joins the audio
    /// thread. Same as dropping the session.
    pub fn stop(self) {}
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
        if let Some(h) = self.handle.take() {
            // A panic that escaped the audio thread must not take the caller down.
            let _ = h.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Names of all output devices, for device pickers. Empty if enumeration fails.
pub fn list_output_devices() -> Vec<String> {
    catch_unwind(|| output_devices().map(|d| d.into_iter().map(|(n, _)| n).collect()).unwrap_or_default())
        .unwrap_or_default()
}

fn output_devices() -> Result<Vec<(String, Device)>> {
    let host = cpal::default_host();
    Ok(host
        .output_devices()?
        .filter_map(|d| d.name().ok().map(|n| (n, d)))
        .collect())
}

fn input_devices() -> Result<Vec<(String, Device)>> {
    let host = cpal::default_host();
    Ok(host
        .input_devices()?
        .filter_map(|d| d.name().ok().map(|n| (n, d)))
        .collect())
}

/// The default format of every output in English, for the problem report.
pub fn output_formats() -> Vec<(String, String)> {
    catch_unwind(|| {
        output_devices()
            .unwrap_or_default()
            .into_iter()
            .map(|(name, device)| {
                let format = match device.default_output_config() {
                    Ok(c) => format!("{} Hz, {} channels, {:?}", c.sample_rate().0, c.channels(), c.sample_format()),
                    Err(e) => format!("format unreadable: {e}"),
                };
                (name, format)
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Case-folds text for device name matching. Unlike plain `str::to_lowercase()`,
/// Turkish `İ` becomes plain `i` (without a stray combining dot U+0307), while
/// ASCII `I` still becomes `i` so English device names keep matching.
pub fn fold_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'İ' => out.push('i'),
            '\u{0307}' => {}
            _ => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// Whether a device name matches a name needle (case-insensitive substring).
/// The Bluetooth "Hands-Free" endpoint is telephone quality, so it only matches
/// when asked for by name. An empty needle matches nothing.
pub fn name_matches(name: &str, needle: &str) -> bool {
    let needle_l = fold_case(needle.trim());
    if needle_l.is_empty() {
        return false;
    }
    let n = fold_case(name);
    n.contains(&needle_l) && (needle_l.contains("hands-free") || !n.contains("hands-free"))
}

/// Finds the first device (from `output_devices` or `input_devices`) whose name matches `needle`.
pub fn find_device(devices: &[(String, Device)], needle: &str) -> Option<(String, Device)> {
    devices.iter().find(|(name, _)| name_matches(name, needle)).cloned()
}

/// One-line description of a device's default config, for `--list`.
pub fn describe(cfg: Result<SupportedStreamConfig, DefaultStreamConfigError>) -> String {
    cfg.map(|c| tf!("{} Hz, {} kanal, {:?}", "{} Hz, {} channels, {:?}", c.sample_rate().0, c.channels(), c.sample_format()))
        .unwrap_or_else(|e| tf!("biçim okunamadı: {e}", "could not read the format: {e}"))
}

/// Lists output and input devices as printable lines (name plus default format).
/// Outputs are `(name, line)` pairs so callers can add per-device details.
pub fn describe_devices() -> Result<(Vec<(String, String)>, Vec<String>)> {
    let outs = output_devices()?
        .iter()
        .map(|(n, d)| (n.clone(), format!("{n}  [{}]", describe(d.default_output_config()))))
        .collect();
    let ins = input_devices()?
        .iter()
        .map(|(n, d)| format!("{n}  [{}]", describe(d.default_input_config())))
        .collect();
    Ok((outs, ins))
}

fn output_config(device: &Device, name: &str) -> Result<StreamConfig> {
    f32_config(device.default_output_config(), name)
}

fn f32_config(cfg: Result<SupportedStreamConfig, DefaultStreamConfigError>, name: &str) -> Result<StreamConfig> {
    let cfg = cfg.with_context(|| tf!("{name}: biçim okunamadı", "{name}: could not read the format"))?;
    if cfg.sample_format() != SampleFormat::F32 {
        bail!("{}", tf!("{name}: desteklenmeyen örnek biçimi {:?}", "{name}: unsupported sample format {:?}", cfg.sample_format()));
    }
    Ok(cfg.config())
}

/// Windows: loopback capture records the sink output device itself, so the
/// capture config is the sink's output config.
#[cfg(not(target_os = "macos"))]
fn capture_source(sink: &Device, sink_cfg: &StreamConfig, _needle: &str) -> Result<(Device, StreamConfig)> {
    Ok((sink.clone(), sink_cfg.clone()))
}

/// macOS: the sink (BlackHole) is also an input device; record from that one.
/// Its channel count / sample rate may differ from its output side.
#[cfg(target_os = "macos")]
fn capture_source(_sink: &Device, _sink_cfg: &StreamConfig, needle: &str) -> Result<(Device, StreamConfig)> {
    let inputs = input_devices()?;
    let (name, dev) = find_device(&inputs, needle).ok_or_else(|| {
        anyhow::anyhow!("{}", tf!("kaynak (yutak) giriş cihazı bulunamadı: {needle} (BlackHole 2ch kurulu mu? `brew install blackhole-2ch`)", "sound source input not found: {needle} (is BlackHole 2ch installed? `brew install blackhole-2ch`)"))
    })?;
    let cfg = f32_config(dev.default_input_config(), &name)?;
    Ok((dev, cfg))
}

/// Error callback shared by all streams: remember the failure, make the other
/// output stop waiting for this one right away, and wake the audio thread.
fn on_error(
    failed: Arc<AtomicBool>,
    active_idx: Option<usize>,
    ctl: Arc<Ctl>,
    tx: Sender<Cmd>,
) -> impl FnMut(cpal::StreamError) + Send + 'static {
    move |_e| stream_failed(&failed, active_idx, &ctl, &tx)
}

fn stream_failed(failed: &AtomicBool, active_idx: Option<usize>, ctl: &Ctl, tx: &Sender<Cmd>) {
    if let Some(i) = active_idx {
        ctl.set_active(i, false);
    }
    if !failed.swap(true, Relaxed) {
        let _ = tx.send(Cmd::Wake);
    }
}

/// Either kind of output stream. Only held: dropping it stops the sound.
#[allow(dead_code)]
enum OutStream {
    Cpal(Stream),
    #[cfg(windows)]
    Game(crate::wasapi_out::GameStream),
}

struct OutSlot {
    name: String,
    /// Sample rate of the sink the Reader was built for.
    src_rate: u32,
    failed: Arc<AtomicBool>,
    /// What the slot was built for; a change rebuilds it.
    transport: Option<Transport>,
    wanted_game: bool,
    game_stream: Option<Result<u32, String>>,
    _stream: OutStream,
}

/// Either kind of keepalive stream on the sink. Only held: dropping it stops the stream.
#[allow(dead_code)]
enum KeepaliveStream {
    Cpal(Stream),
    #[cfg(windows)]
    Game(crate::wasapi_out::GameStream),
}

/// Either kind of capture stream on the sink. Only held: dropping it stops the stream.
#[allow(dead_code)]
enum CaptureStream {
    Cpal(Stream),
    #[cfg(windows)]
    Loopback(crate::wasapi_out::LoopbackStream),
}

struct SinkSlot {
    name: String,
    src_rate: u32,
    failed: Arc<AtomicBool>,
    wanted_low_latency: bool,
    capture_period_us: Option<u32>,
    _keepalive: KeepaliveStream,
    _capture: CaptureStream,
}

/// Everything the audio thread owns.
struct Worker {
    src: String,
    needles: [String; 2],
    manage_default: bool,
    le_low_latency: bool,
    force_game_stream: bool,
    transports: TransportCache,
    ctl: Arc<Ctl>,
    shared: Arc<Mutex<Status>>,
    tx: Sender<Cmd>,
    status: Status,
    sink: Option<SinkSlot>,
    out: [Option<OutSlot>; 2],
    /// Per output: the Bluetooth link was reported down on the previous tick.
    link_was_down: [bool; 2],
    queues: [Queue; 2],
    guard: Option<DefaultGuard>,
    default_error: DefaultError,
    /// Last cushion floor pushed to `ctl`, in tenths of a ms (so `tick` never
    /// clobbers adaptive underrun bumps while the sink period stays the same).
    last_cushion_floor_tenths: Option<i32>,
    /// Windows: the sink endpoint's master controls, polled for mute.
    #[cfg(windows)]
    sink_volume: Option<crate::endpoint_volume::EndpointVolume>,
}

impl Worker {
    fn new(config: &SessionConfig, ctl: Arc<Ctl>, shared: Arc<Mutex<Status>>, tx: Sender<Cmd>) -> Self {
        let status = lock(&shared).clone();
        let new_queue = || -> Queue { Arc::new(Mutex::new(VecDeque::new())) };
        Self {
            src: config.src.clone(),
            needles: [config.a.clone(), config.b.clone()],
            manage_default: config.manage_default_device,
            le_low_latency: config.le_low_latency,
            force_game_stream: config.force_game_stream,
            transports: TransportCache::default(),
            ctl,
            shared,
            tx,
            status,
            sink: None,
            out: [None, None],
            link_was_down: [false, false],
            queues: [new_queue(), new_queue()],
            guard: None,
            default_error: DefaultError::default(),
            last_cushion_floor_tenths: None,
            #[cfg(windows)]
            sink_volume: None,
        }
    }

    fn set_devices(&mut self, src: String, a: String, b: String) {
        self.status.sink.needle = src.clone();
        self.status.a.needle = a.clone();
        self.status.b.needle = b.clone();
        self.src = src;
        self.needles = [a, b];
        self.link_was_down = [false, false];
    }

    fn out_status(&mut self, idx: usize) -> &mut DeviceStatus {
        if idx == 0 {
            &mut self.status.a
        } else {
            &mut self.status.b
        }
    }

    /// One pass of "make reality match the configuration".
    fn tick(&mut self) {
        let devices = match output_devices() {
            Ok(d) => d,
            // Enumeration itself failed: keep what runs now and look again later.
            Err(e) => {
                if self.sink.is_none() {
                    self.status.sink.state = DeviceState::Error(tf!("cihazlar listelenemedi: {e}", "could not list the devices: {e}"));
                    *lock(&self.shared) = self.status.clone();
                }
                return;
            }
        };
        let sink_name = find_device(&devices, &self.src).map(|(n, _)| n);
        self.update_default_device(sink_name.as_deref());
        self.update_sink(&devices, sink_name.as_deref());
        // The audio API cannot see a lost Bluetooth link; this can.
        let paired = bluetooth::paired_devices();
        let names = devices.iter().map(|(n, _)| n.clone()).collect();
        let transports = self.transports.refresh(names, Instant::now(), transport::render_transports).to_vec();
        self.status.sink.transport =
            self.status.sink.name.as_deref().and_then(|n| transport::transport_of(&transports, n));
        for idx in 0..2 {
            self.update_output(idx, &devices, sink_name.as_deref(), &paired, &transports);
            self.update_le_active();
        }
        self.update_cushion_floor();
        self.status.default_device_managed = self.guard.is_some() && default_device::SUPPORTED;
        *lock(&self.shared) = self.status.clone();
    }

    fn update_cushion_floor(&mut self) {
        let capture_period = self.sink.as_ref().and_then(|s| s.capture_period_us);
        let floor = engine::recommended_cushion_ms(capture_period, self.wants_low_latency());
        let tenths = (floor * 10.0).round() as i32;
        if self.last_cushion_floor_tenths != Some(tenths) {
            self.last_cushion_floor_tenths = Some(tenths);
            self.ctl.set_cushion_floor_ms(floor);
        }
    }

    fn update_default_device(&mut self, sink_name: Option<&str>) {
        let want = self.manage_default && default_device::SUPPORTED;
        if let Some(g) = &self.guard {
            // No source chosen any more: the old one is handed back too.
            let stale_sink = self.src.trim().is_empty() || sink_name.is_some_and(|n| n != g.sink_name());
            if !want || stale_sink {
                if let Some(mut g) = self.guard.take() {
                    self.default_error.restored(g.restore());
                }
            }
        }
        if want && self.guard.is_none() {
            if let Some(name) = sink_name {
                let engaged = DefaultGuard::engage(name).map(|g| self.guard = Some(g));
                self.default_error.engaged(engaged);
            }
        } else if !want {
            self.default_error.unmanaged();
        }
        self.status.default_device_error = self.default_error.text.clone();
    }

    fn update_sink(&mut self, devices: &[(String, Device)], resolved: Option<&str>) {
        let wanted_low_latency = self.wants_low_latency();
        if let Some(s) = &self.sink {
            let gone = s.failed.load(Relaxed)
                || resolved != Some(s.name.as_str())
                || s.wanted_low_latency != wanted_low_latency;
            if gone {
                // Streams first; outputs keep running (silently) until the new
                // sink shows up, and are rebuilt if its sample rate differs.
                self.sink = None;
                self.close_sink_volume();
            }
        }
        if self.sink.is_none() {
            self.status.sink.name = resolved.map(String::from);
            let (state, game_stream) = match resolved {
                // No source chosen is a normal state, not a fault.
                None if self.src.trim().is_empty() => (DeviceState::Missing, None),
                None => (DeviceState::Error(sink_missing_text(&self.src)), None),
                Some(name) => {
                    let dev = devices.iter().find(|(n, _)| n == name).map(|(_, d)| d.clone());
                    match dev.map(|d| self.build_sink(name, &d, wanted_low_latency)) {
                        Some(Ok((slot, gs))) => {
                            self.sink = Some(slot);
                            self.open_sink_volume(name);
                            (DeviceState::Playing, gs)
                        }
                        Some(Err(e)) => (DeviceState::Error(format!("{e:#}")), None),
                        None => (DeviceState::Missing, None),
                    }
                }
            };
            self.status.sink.state = state;
            self.status.sink.game_stream = game_stream;
        }
    }

    fn update_output(
        &mut self,
        idx: usize,
        devices: &[(String, Device)],
        sink_name: Option<&str>,
        paired: &[PairedDevice],
        transports: &[(String, Transport)],
    ) {
        let needle = self.needles[idx].clone();
        let resolved = find_device(devices, &needle);
        let resolved_name = resolved.as_ref().map(|(n, _)| n.clone());
        // A running output keeps its transport while the lookup has no answer.
        let transport = resolved_name.as_deref().and_then(|n| {
            transport::transport_of(transports, n)
                .or_else(|| self.out[idx].as_ref().filter(|o| o.name == n).and_then(|o| o.transport))
        });
        // A Bluetooth output whose link is down (twice in a row) counts as absent.
        let link = resolved_name
            .as_deref()
            .filter(|_| transport::uses_classic_link(transport))
            .and_then(|n| bluetooth::link_state(n, paired));
        let link_down = bluetooth::confirmed_down(&mut self.link_was_down[idx], link);
        let sink_rate = self.sink.as_ref().map(|s| s.src_rate);

        // Why this output must not use the resolved device, if anything.
        let conflict = match &resolved_name {
            Some(n) if Some(n.as_str()) == sink_name => {
                Some(t!("yutak cihaz aynı zamanda çıkış olamaz (ses sonsuz döngüye girer)", "the sound source cannot also be an ear (the sound would loop)").to_string())
            }
            Some(n) if idx == 1 && find_device(devices, &self.needles[0]).is_some_and(|(a, _)| a == *n) => {
                Some(t!("A ile aynı cihaz seçilmiş", "the same device as A").to_string())
            }
            _ => None,
        };

        let wanted_game = self.wants_low_latency();
        if let Some(o) = &mut self.out[idx] {
            let keep = !link_down
                && conflict.is_none()
                && !o.failed.load(Relaxed)
                && resolved_name.as_deref() == Some(o.name.as_str())
                && sink_rate.map_or(true, |r| r == o.src_rate)
                && wanted_game == o.wanted_game;
            if keep {
                // Transport metadata can arrive or change without requiring a stream rebuild
                // when the stream kind (ordinary vs low-latency game stream) stays the same.
                o.transport = transport;
            } else {
                self.out[idx] = None;
                self.ctl.set_active(idx, false);
            }
        }

        if self.out[idx].is_none() {
            let state = match (&resolved, conflict) {
                (None, _) => DeviceState::Missing,
                (Some(_), _) if link_down => DeviceState::Missing,
                (Some(_), Some(c)) => DeviceState::Error(c),
                (Some((name, dev)), None) => match sink_rate {
                    None => DeviceState::Error(t!("yutak cihaz hazır değil, bekleniyor", "waiting for the sound source").into()),
                    Some(rate) => match self.build_output(idx, name, dev, rate, transport) {
                        Ok(slot) => {
                            self.out[idx] = Some(slot);
                            self.ctl.set_active(idx, true);
                            DeviceState::Playing
                        }
                        Err(e) => DeviceState::Error(format!("{e:#}")),
                    },
                },
            };
            let game_stream = self.out[idx].as_ref().and_then(|o| o.game_stream.clone());
            let st = self.out_status(idx);
            st.name = resolved_name;
            st.state = state;
            st.transport = transport;
            st.game_stream = game_stream;
        } else {
            let st = self.out_status(idx);
            st.name = resolved_name;
            st.state = DeviceState::Playing;
            st.transport = transport;
        }
    }

    fn wants_low_latency(&self) -> bool {
        cfg!(windows) && (self.force_game_stream || self.le_low_latency)
    }

    /// Tells the Readers (and front ends) whether the LE Audio delay applies.
    fn update_le_active(&self) {
        let le = (0..2).any(|idx| {
            self.ctl.is_active(idx) && self.out[idx].as_ref().is_some_and(|o| o.transport == Some(Transport::LeAudio))
        });
        self.ctl.le_active.store(le, Relaxed);
    }

    fn build_output(
        &mut self,
        idx: usize,
        name: &str,
        device: &Device,
        src_rate: u32,
        transport: Option<Transport>,
    ) -> Result<OutSlot> {
        // Anything left in the queue is old audio that must not be played.
        lock(&self.queues[idx]).clear();
        let wanted_game = self.wants_low_latency();
        let slot = |failed, game_stream, stream| OutSlot {
            name: name.into(),
            src_rate,
            failed,
            transport,
            wanted_game,
            game_stream,
            _stream: stream,
        };
        // Why the low-latency stream is not used although it was wanted.
        #[cfg(windows)]
        let fallback = if wanted_game {
            let failed = Arc::new(AtomicBool::new(false));
            match self.start_game_stream(idx, name, src_rate, failed.clone()) {
                Ok(s) => {
                    let period = s.period_us();
                    return Ok(slot(failed, Some(Ok(period)), OutStream::Game(s)));
                }
                Err(e) => Some(Err(e)),
            }
        } else {
            None
        };
        #[cfg(not(windows))]
        let fallback = None;
        let cfg = output_config(device, name)?;
        let queue = self.queues[idx].clone();
        let ctl = self.ctl.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let mut reader = Reader::new(idx, src_rate, cfg.sample_rate.0, cfg.channels as usize);
        let stream = device.build_output_stream(
            &cfg,
            move |out: &mut [f32], _| reader.fill(out, &queue, &ctl),
            on_error(failed.clone(), Some(idx), self.ctl.clone(), self.tx.clone()),
            None,
        )?;
        stream.play()?;
        Ok(slot(failed, fallback, OutStream::Cpal(stream)))
    }

    #[cfg(windows)]
    fn start_game_stream(
        &self,
        idx: usize,
        name: &str,
        src_rate: u32,
        failed: Arc<AtomicBool>,
    ) -> Result<crate::wasapi_out::GameStream, String> {
        let queue = self.queues[idx].clone();
        let (ctl, err_ctl, tx) = (self.ctl.clone(), self.ctl.clone(), self.tx.clone());
        crate::wasapi_out::GameStream::start(
            name,
            move |rate, channels| {
                let mut reader = Reader::new(idx, src_rate, rate, channels);
                move |out: &mut [f32]| reader.fill(out, &queue, &ctl)
            },
            move || stream_failed(&failed, Some(idx), &err_ctl, &tx),
        )
    }

    fn build_sink(
        &mut self,
        name: &str,
        device: &Device,
        wanted_low_latency: bool,
    ) -> Result<(SinkSlot, Option<Result<u32, String>>)> {
        let failed = Arc::new(AtomicBool::new(false));
        // Old audio belongs to the old sink.
        for q in &self.queues {
            lock(q).clear();
        }

        // Start keepalive first so on Windows IAudioClient3 lowers the sink
        // endpoint's shared engine period before loopback capture attaches.
        #[cfg(windows)]
        let (keepalive, ka_err) = if wanted_low_latency {
            let ka_ctl = self.ctl.clone();
            let err_ctl = self.ctl.clone();
            let err_failed = failed.clone();
            let tx = self.tx.clone();
            match crate::wasapi_out::GameStream::start(
                name,
                move |rate, channels| make_keepalive_fill(ka_ctl, rate, channels),
                move || stream_failed(&err_failed, None, &err_ctl, &tx),
            ) {
                Ok(s) => (Some(KeepaliveStream::Game(s)), None),
                Err(e) => (None, Some(e)),
            }
        } else {
            (None, None)
        };
        #[cfg(not(windows))]
        let (keepalive, ka_err): (Option<KeepaliveStream>, Option<String>) = (None, None);

        let keepalive = match keepalive {
            Some(k) => k,
            None => {
                let ka_cfg = output_config(device, name)?;
                let mut fill = make_keepalive_fill(self.ctl.clone(), ka_cfg.sample_rate.0, ka_cfg.channels as usize);
                let stream = device.build_output_stream(
                    &ka_cfg,
                    move |out: &mut [f32], _| fill(out),
                    on_error(failed.clone(), None, self.ctl.clone(), self.tx.clone()),
                    None,
                )?;
                stream.play()?;
                KeepaliveStream::Cpal(stream)
            }
        };

        // Capture of the sink (event-driven loopback on Windows when low latency
        // is wanted, else cpal loopback / BlackHole input on macOS).
        #[cfg(windows)]
        let (capture, capture_rate, capture_period_us, cap_err) = if wanted_low_latency {
            let cap_queues = self.queues.clone();
            let cap_ctl = self.ctl.clone();
            let err_ctl = self.ctl.clone();
            let err_failed = failed.clone();
            let tx = self.tx.clone();
            match crate::wasapi_out::LoopbackStream::start(
                name,
                move |rate, channels| make_capture_sink(cap_queues, cap_ctl, rate, channels),
                move || stream_failed(&err_failed, None, &err_ctl, &tx),
            ) {
                Ok(s) => {
                    let rate = s.rate();
                    let period = s.period_us();
                    (Some(CaptureStream::Loopback(s)), Some(rate), Some(period), None)
                }
                Err(e) => (None, None, None, Some(e)),
            }
        } else {
            (None, None, None, None)
        };
        #[cfg(not(windows))]
        let (capture, capture_rate, capture_period_us, cap_err): (Option<CaptureStream>, Option<u32>, Option<u32>, Option<String>) =
            (None, None, None, None);

        let (capture, src_rate) = match (capture, capture_rate) {
            (Some(c), Some(r)) => (c, r),
            _ => {
                let ka_cfg = output_config(device, name)?;
                let (cap_dev, cap_cfg) = capture_source(device, &ka_cfg, &self.src)?;
                let src_rate = cap_cfg.sample_rate.0;
                let mut on_data = make_capture_sink(self.queues.clone(), self.ctl.clone(), src_rate, cap_cfg.channels as usize);
                let stream = cap_dev.build_input_stream(
                    &cap_cfg,
                    move |data: &[f32], _| on_data(data),
                    on_error(failed.clone(), None, self.ctl.clone(), self.tx.clone()),
                    None,
                )?;
                stream.play()?;
                (CaptureStream::Cpal(stream), src_rate)
            }
        };

        let game_stream = if !wanted_low_latency {
            None
        } else if let Some(e) = ka_err.or(cap_err) {
            Some(Err(e))
        } else {
            Some(Ok(capture_period_us.unwrap_or(0)))
        };

        Ok((
            SinkSlot {
                name: name.into(),
                src_rate,
                failed,
                wanted_low_latency,
                capture_period_us,
                _keepalive: keepalive,
                _capture: capture,
            },
            game_stream,
        ))
    }

    /// Windows: starts following the sink endpoint's mute (see `poll_volume`).
    #[cfg(windows)]
    fn open_sink_volume(&mut self, sink_name: &str) {
        self.sink_volume = crate::endpoint_volume::EndpointVolume::open(sink_name).ok();
        self.poll_volume();
    }

    #[cfg(not(windows))]
    fn open_sink_volume(&mut self, _sink_name: &str) {}

    #[cfg(windows)]
    fn close_sink_volume(&mut self) {
        self.sink_volume = None;
        self.ctl.sink_gain.store(1000, Relaxed);
    }

    #[cfg(not(windows))]
    fn close_sink_volume(&mut self) {}

    /// Windows: keyboard volume keys and mute act on the sink endpoint once the
    /// sink is the default device. Measured on the target machine: WASAPI
    /// loopback already follows the endpoint's volume LEVEL (so that must not be
    /// applied again) but NOT its mute, so mute is mirrored here as a gain of 0.
    /// Called about 10 times a second.
    #[cfg(windows)]
    fn poll_volume(&mut self) {
        if let Some(v) = &self.sink_volume {
            if let Ok(muted) = v.muted() {
                self.ctl.sink_gain.store(if muted { 0 } else { 1000 }, Relaxed);
            }
        }
    }

    #[cfg(not(windows))]
    fn poll_volume(&mut self) {}

    /// Drops every stream and marks all outputs inactive (after a panic, or on stop).
    fn teardown(&mut self) {
        self.sink = None;
        self.close_sink_volume();
        self.out = [None, None];
        self.ctl.set_active(0, false);
        self.ctl.set_active(1, false);
        self.ctl.le_active.store(false, Relaxed);
    }

    fn mark_internal_error(&mut self, what: &str) {
        self.teardown();
        let state = DeviceState::Error(tf!("iç hata: {what}", "internal error: {what}"));
        self.status.sink.state = state.clone();
        self.status.a.state = state.clone();
        self.status.b.state = state;
        *lock(&self.shared) = self.status.clone();
    }

    /// Stops the streams, then hands the default device back.
    fn shutdown(&mut self) {
        self.teardown();
        if let Some(mut g) = self.guard.take() {
            let _ = g.restore();
        }
        self.status.default_device_managed = false;
        *lock(&self.shared) = self.status.clone();
    }
}

fn make_keepalive_fill(ctl: Arc<Ctl>, rate: u32, channels: usize) -> impl FnMut(&mut [f32]) {
    let mut frame_idx: u64 = 0;
    move |out: &mut [f32]| {
        let tick = ctl.tick.load(Relaxed);
        for frame in out.chunks_mut(channels) {
            let s = if tick { engine::tick_sample(frame_idx, rate) } else { 0.0 };
            frame.fill(s);
            frame_idx += 1;
        }
    }
}

fn make_capture_sink(queues: [Queue; 2], ctl: Arc<Ctl>, src_rate: u32, channels: usize) -> impl FnMut(&[f32]) {
    let max_len = src_rate as usize * 2;
    move |data: &[f32]| {
        // Source level for the UI meter: before volume, delay and gain.
        ctl.note_source_peak(data);
        for (idx, q) in queues.iter().enumerate() {
            if !ctl.is_active(idx) {
                continue;
            }
            let mut q = lock(q);
            for frame in data.chunks_exact(channels) {
                let l = frame[0];
                let r = if channels > 1 { frame[1] } else { l };
                q.push_back([l, r]);
            }
            let excess = q.len().saturating_sub(max_len);
            q.drain(..excess);
        }
    }
}

fn sink_missing_text(needle: &str) -> String {
    if cfg!(target_os = "macos") {
        tf!("kaynak (yutak) cihaz bulunamadı: {needle} (BlackHole 2ch kurulu mu? `brew install blackhole-2ch`)", "sound source not found: {needle} (is BlackHole 2ch installed? `brew install blackhole-2ch`)")
    } else {
        tf!("kaynak (yutak) cihaz bulunamadı: {needle}", "sound source not found: {needle}")
    }
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| t!("bilinmeyen", "unknown").into())
}

/// Body of the audio thread. COM (Windows) is initialised here, before any cpal
/// call, in the same single-threaded-apartment mode cpal uses itself.
fn audio_thread(
    config: SessionConfig,
    ctl: Arc<Ctl>,
    shared: Arc<Mutex<Status>>,
    tx: Sender<Cmd>,
    rx: Receiver<Cmd>,
    ready: Sender<()>,
) {
    #[cfg(windows)]
    let _com = crate::wincom::ComGuard::new();

    // Marks both outputs inactive from the start: nothing plays yet.
    ctl.set_active(0, false);
    ctl.set_active(1, false);
    let mut worker = Worker::new(&config, ctl, shared, tx);

    let mut last_tick = Instant::now();
    let mut next = last_tick;
    let mut first = true;
    let mut next_poll = last_tick;
    loop {
        let due = next.min(next_poll);
        let wait = due.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Cmd::SetDevices { src, a, b }) => {
                worker.set_devices(src, a, b);
                next = Instant::now();
            }
            Ok(Cmd::SetManageDefault(on)) => {
                worker.manage_default = on;
                next = Instant::now();
            }
            Ok(Cmd::SetLeLowLatency(on)) => {
                worker.le_low_latency = on;
                next = Instant::now();
            }
            Ok(Cmd::Wake) => next = next.min(last_tick + WAKE_GAP),
            Err(RecvTimeoutError::Timeout) => {
                let now = Instant::now();
                if now >= next_poll {
                    next_poll = now + VOLUME_POLL;
                    let _ = catch_unwind(AssertUnwindSafe(|| worker.poll_volume()));
                }
                if now < next {
                    continue;
                }
                if let Err(p) = catch_unwind(AssertUnwindSafe(|| worker.tick())) {
                    // A bug or a driver surprise must not kill the process; report it
                    // and start from a clean slate on the next pass.
                    let text = panic_text(p.as_ref());
                    let _ = catch_unwind(AssertUnwindSafe(|| worker.mark_internal_error(&text)));
                }
                last_tick = Instant::now();
                next = last_tick + RESCAN;
                if first {
                    first = false;
                    let _ = ready.send(());
                }
            }
        }
    }
    // Streams are dropped and the default device is restored before COM goes away.
    let _ = catch_unwind(AssertUnwindSafe(|| worker.shutdown()));
    drop(worker);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needles_match_case_insensitively_on_substrings() {
        assert!(name_matches("Kulaklık (EarPods)", "earpods"));
        assert!(name_matches("Realtek Digital Output (Realtek(R) Audio)", "Realtek Digital Output"));
        assert!(name_matches("Realtek Digital Output", "digital"));
        assert!(name_matches("Kulaklıklar (L-Phonak İşitme Cihazı)", "işitme"));
        assert!(name_matches("Kulaklıklar (L-Phonak işitme cihazı)", "İŞİTME"));
        assert!(!name_matches("Kulaklık (EarPods)", "Phonak"));
    }

    #[test]
    fn empty_needle_matches_nothing() {
        assert!(!name_matches("Kulaklık (EarPods)", ""));
        assert!(!name_matches("Kulaklık (EarPods)", "   "));
    }

    #[test]
    fn hands_free_endpoint_only_when_asked_for() {
        let hf = "Hands-Free AG Audio (L-Phonak)";
        assert!(!name_matches(hf, "Phonak"));
        assert!(name_matches(hf, "Hands-Free"));
        assert!(name_matches("Kulaklıklar (L-Phonak işitme cihazı)", "Phonak"));
    }

    #[test]
    fn device_state_text_is_turkish() {
        assert_eq!(DeviceState::Playing.to_string(), "çalıyor");
        assert_eq!(DeviceState::Missing.to_string(), "bağlı değil");
        assert_eq!(DeviceState::Error("x".into()).to_string(), "hata: x");
    }

    #[test]
    fn a_failed_restore_stays_reported_until_something_succeeds() {
        let mut e = DefaultError::default();
        e.restored(Err("stuck".into()));
        e.unmanaged();
        assert_eq!(e.text.as_deref(), Some("stuck"), "switching management off must not hide it");
        e.engaged(Ok(()));
        assert_eq!(e.text, None);
        // A failure to take the output over is moot once management is off.
        e.engaged(Err("no".into()));
        e.unmanaged();
        assert_eq!(e.text, None);
        e.restored(Err("stuck".into()));
        e.restored(Ok(()));
        assert_eq!(e.text, None);
    }

    #[test]
    fn config_from_settings_carries_devices_and_calibration() {
        let s = Settings { offset_ms: 150, a: "USB".into(), b: "".into(), manage_default_device: true, ..Settings::default() };
        let c = SessionConfig::from(&s);
        assert_eq!((c.a.as_str(), c.b.as_str()), ("USB", ""));
        assert!(c.manage_default_device);
        assert!(c.le_low_latency && !c.force_game_stream);
        assert_eq!(c.initial.unwrap().offset_ms, 150);
    }

    #[test]
    fn session_without_any_devices_starts_reports_and_stops() {
        // Needles that match nothing: the session must still start, report the
        // sink as not playing and A/B as missing, and stop cleanly (also on CI
        // machines without audio hardware).
        let s = Session::start(SessionConfig {
            src: "zz-no-such-sink".into(),
            a: "zz-no-such-a".into(),
            b: "zz-no-such-b".into(),
            manage_default_device: false,
            le_low_latency: true,
            force_game_stream: false,
            initial: None,
        });
        let st = s.status();
        assert_ne!(st.sink.state, DeviceState::Playing);
        assert_eq!(st.a.state, DeviceState::Missing);
        assert_eq!(st.b.state, DeviceState::Missing);
        assert!(!s.ctl().is_active(0) && !s.ctl().is_active(1));
        s.stop();
    }
}
