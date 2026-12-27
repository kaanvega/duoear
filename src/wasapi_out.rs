//! Low-latency WASAPI streams (Windows only):
//! - [`GameStream`]: event-driven shared-mode render tagged as game audio with
//!   the smallest engine period via `IAudioClient3`. Used for outputs and the
//!   sink keepalive (lowering the sink endpoint's engine period for loopback).
//! - [`LoopbackStream`]: event-driven shared-mode loopback capture using
//!   standard `IAudioClient::Initialize` (since `IAudioClient3::InitializeSharedAudioStream`
//!   rejects `AUDCLNT_STREAMFLAGS_LOOPBACK`).
//!
//! LE Audio uses the BAP "High reliability" QoS for media playback and "Low
//! latency" QoS for video game playback, and Windows learns the use from the
//! stream category. That `AudioCategory_GameMedia` is the category that selects
//! the latter is our inference, not something Microsoft documents.

use crate::{t, tf};
use crate::wincom::{self, ComGuard};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::{w, Interface, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Media::Audio::{
    AudioCategory_GameMedia, AudioClientProperties, IAudioCaptureClient, IAudioClient, IAudioClient2, IAudioClient3,
    IAudioRenderClient, IMMDevice, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMOPTIONS_NONE, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW, SetEvent, WaitForMultipleObjects,
};

/// Longest wait for the stream to start, and for it to stop on drop.
const START_TIMEOUT: Duration = Duration::from_secs(5);
const LOOPBACK_START_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_TIMEOUT: Duration = Duration::from_secs(1);
/// Without a buffer event for this long, ask whether the device is still there.
const EVENT_TIMEOUT_MS: u32 = 500;

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// An auto-reset event handle, closed when the last owner lets go of it.
struct Event(HANDLE);

// SAFETY: a kernel event handle may be used and closed from any thread.
unsafe impl Send for Event {}
// SAFETY: as above; SetEvent and waiting are thread safe.
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Self, String> {
        // SAFETY: an unnamed auto-reset event with default security.
        unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map(Event)
            .map_err(|e| tf!("olay oluşturulamadı: {e}", "could not create an event: {e}"))
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The mix format as WASAPI allocated it.
struct MixFormat(*mut WAVEFORMATEX);

impl MixFormat {
    /// (sample rate, channels) when the format is 32-bit float.
    fn float_layout(&self) -> Result<(u32, usize), String> {
        // SAFETY: GetMixFormat returned a complete WAVEFORMATEX; when its tag and
        // size say so it is a WAVEFORMATEXTENSIBLE. Both are packed, so fields
        // are read unaligned.
        let (format, float) = unsafe {
            let format = self.0.read_unaligned();
            let extra = std::mem::size_of::<WAVEFORMATEXTENSIBLE>() - std::mem::size_of::<WAVEFORMATEX>();
            let float = match format.wFormatTag {
                WAVE_FORMAT_IEEE_FLOAT => true,
                WAVE_FORMAT_EXTENSIBLE if format.cbSize as usize >= extra => {
                    let ext = self.0 as *const WAVEFORMATEXTENSIBLE;
                    std::ptr::addr_of!((*ext).SubFormat).read_unaligned() == SUBTYPE_IEEE_FLOAT
                }
                _ => false,
            };
            (format, float)
        };
        let (rate, channels, bits) = (format.nSamplesPerSec, format.nChannels, format.wBitsPerSample);
        if !float || bits != 32 || channels == 0 || rate == 0 {
            return Err(tf!("desteklenmeyen örnek biçimi ({bits} bit)", "unsupported sample format ({bits} bit)"));
        }
        Ok((rate, channels as usize))
    }
}

impl Drop for MixFormat {
    fn drop(&mut self) {
        // SAFETY: allocated by GetMixFormat with CoTaskMemAlloc, freed once.
        unsafe { CoTaskMemFree(Some(self.0 as *const _)) };
    }
}

/// Keeps the thread in the "Pro Audio" MMCSS class while alive.
struct ProAudio(Option<HANDLE>);

impl ProAudio {
    fn join() -> Self {
        let mut task = 0u32;
        // SAFETY: the task name is a static string and `task` a valid out-pointer.
        // Failure only means normal priority.
        Self(unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.ok())
    }
}

impl Drop for ProAudio {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            // SAFETY: the handle came from AvSetMmThreadCharacteristicsW on this thread.
            let _ = unsafe { AvRevertMmThreadCharacteristics(h) };
        }
    }
}

/// Activates a fresh client on the endpoint and tags it as game audio, which
/// must happen before it is initialised.
fn game_client(dev: &IMMDevice) -> Result<IAudioClient2, String> {
    // SAFETY: activating a documented interface on an MMDevice.
    let client: IAudioClient2 = unsafe { dev.Activate(CLSCTX_ALL, None) }.map_err(|e| tf!("ses istemcisi açılamadı: {e}", "could not open the audio client: {e}"))?;
    let properties = AudioClientProperties {
        cbSize: std::mem::size_of::<AudioClientProperties>() as u32,
        bIsOffload: BOOL(0),
        eCategory: AudioCategory_GameMedia,
        Options: AUDCLNT_STREAMOPTIONS_NONE,
    };
    // SAFETY: `properties` is fully initialised with its correct size.
    unsafe { client.SetClientProperties(&properties) }.map_err(|e| tf!("akış kategorisi ayarlanamadı: {e}", "could not set the stream category: {e}"))?;
    Ok(client)
}

/// The smallest engine period through IAudioClient3; the period in frames.
fn init_small_period(client: &IAudioClient2, format: *const WAVEFORMATEX) -> windows::core::Result<u32> {
    let client: IAudioClient3 = client.cast()?;
    let (mut default, mut fundamental, mut min, mut max) = (0, 0, 0, 0);
    // SAFETY: `format` is the live mix format and the out-pointers are valid.
    unsafe {
        client.GetSharedModeEnginePeriod(format, &mut default, &mut fundamental, &mut min, &mut max)?;
        client.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, min, format, None)?;
    }
    Ok(min)
}

/// An initialised, not yet started stream. The fields are declared in the order
/// they must be released in.
struct Stream {
    render: IAudioRenderClient,
    client: IAudioClient,
    ready: Event,
    frames: u32,
    channels: usize,
    rate: u32,
    period_us: u32,
}

impl Stream {
    fn open(name: &str) -> Result<Self, String> {
        let dev = wincom::find_render_device(name)?.ok_or_else(|| tf!("cihaz bulunamadı: {name}", "device not found: {name}"))?;
        let mut client = game_client(&dev)?;
        // SAFETY: the client is live; the result is owned by `MixFormat`.
        let format = MixFormat(unsafe { client.GetMixFormat() }.map_err(|e| tf!("biçim okunamadı: {e}", "could not read the format: {e}"))?);
        let (rate, channels) = format.float_layout()?;
        let period_us = match init_small_period(&client, format.0) {
            Ok(frames) => (frames as u64 * 1_000_000 / rate as u64) as u32,
            Err(_) => {
                // A client whose initialisation failed must not be reused.
                client = game_client(&dev)?;
                let mut hns = 0i64;
                // SAFETY: the format is the live mix format; zero durations ask
                // for the default period, as shared event mode requires.
                unsafe {
                    client
                        .Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, 0, format.0, None)
                        .map_err(|e| tf!("akış açılamadı: {e}", "could not open the stream: {e}"))?;
                    let _ = client.GetDevicePeriod(Some(&mut hns), None);
                }
                (hns.max(0) / 10) as u32
            }
        };
        let ready = Event::new()?;
        let client: IAudioClient = client.cast().map_err(|e| tf!("ses istemcisi açılamadı: {e}", "could not open the audio client: {e}"))?;
        // SAFETY: calls on an initialised event-driven client; the event outlives it.
        let (frames, render) = unsafe {
            client.SetEventHandle(ready.0).map_err(|e| tf!("olay bağlanamadı: {e}", "could not attach the event: {e}"))?;
            let frames = client.GetBufferSize().map_err(|e| tf!("arabellek boyu okunamadı: {e}", "could not read the buffer size: {e}"))?;
            let render: IAudioRenderClient = client.GetService().map_err(|e| tf!("çalma hizmeti alınamadı: {e}", "could not get the render service: {e}"))?;
            (frames, render)
        };
        Ok(Self { render, client, ready, frames, channels, rate, period_us })
    }

    /// Starts with a buffer of silence and feeds the device until `stop` is set.
    fn run(&self, stop: &Event, fill: &mut dyn FnMut(&mut [f32])) -> Result<(), String> {
        let gone = |e: windows::core::Error| tf!("akış koptu: {e}", "the stream broke off: {e}");
        // SAFETY: the whole buffer of a stream that has not started is free.
        unsafe {
            self.render.GetBuffer(self.frames).map_err(gone)?;
            self.render.ReleaseBuffer(self.frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32).map_err(gone)?;
            self.client.Start().map_err(gone)?;
        }
        let handles = [stop.0, self.ready.0];
        loop {
            // SAFETY: both handles stay open for the whole loop.
            let wait = unsafe { WaitForMultipleObjects(&handles, false, EVENT_TIMEOUT_MS) };
            if wait == WAIT_OBJECT_0 {
                return Ok(());
            }
            if wait != WAIT_TIMEOUT && wait.0 != WAIT_OBJECT_0.0 + 1 {
                return Err(t!("akış beklenirken hata", "error while waiting for the stream").into());
            }
            // Also how a lost device shows up when the events stop coming.
            // SAFETY: getter on a started client.
            let padding = unsafe { self.client.GetCurrentPadding() }.map_err(gone)?;
            let free = self.frames.saturating_sub(padding);
            if free == 0 {
                continue;
            }
            // SAFETY: GetBuffer hands out `free` frames of the f32 mix format
            // (checked in `open`), writable until the matching ReleaseBuffer.
            unsafe {
                let data = self.render.GetBuffer(free).map_err(gone)?;
                let out = std::slice::from_raw_parts_mut(data as *mut f32, free as usize * self.channels);
                out.fill(0.0);
                fill(out);
                self.render.ReleaseBuffer(free, 0).map_err(gone)?;
            }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: stopping a client is valid whether or not it was started.
        let _ = unsafe { self.client.Stop() };
    }
}

/// A running low-latency output. Dropping it stops the stream.
pub struct GameStream {
    stop: Arc<Event>,
    /// Disconnects when the stream thread is done.
    done: Receiver<()>,
    handle: Option<JoinHandle<()>>,
    period_us: u32,
}

impl GameStream {
    /// Opens the output with this exact friendly name and starts playing.
    ///
    /// `make_fill` gets the stream's sample rate and channel count and returns
    /// the closure that fills each buffer (interleaved f32), which runs on the
    /// stream's own thread. `on_error` is called once if a running stream dies.
    pub fn start<M, F, E>(name: &str, make_fill: M, on_error: E) -> Result<Self, String>
    where
        M: FnOnce(u32, usize) -> F + Send + 'static,
        F: FnMut(&mut [f32]),
        E: FnOnce() + Send + 'static,
    {
        let stop = Arc::new(Event::new()?);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        let (name, thread_stop) = (name.to_string(), stop.clone());
        let handle = std::thread::Builder::new()
            .name("duoear-wasapi".into())
            .spawn(move || stream_thread(&name, &thread_stop, make_fill, on_error, ready_tx, done_tx))
            .map_err(|e| tf!("ses iş parçacığı başlatılamadı: {e}", "could not start the audio thread: {e}"))?;
        let mut stream = GameStream { stop, done, handle: Some(handle), period_us: 0 };
        match ready_rx.recv_timeout(START_TIMEOUT) {
            Ok(Ok(period_us)) => {
                stream.period_us = period_us;
                Ok(stream)
            }
            // Dropping `stream` tells a thread that is still busy to stop.
            Ok(Err(e)) => Err(e),
            Err(_) => Err(t!("akış zamanında başlamadı", "the stream did not start in time").into()),
        }
    }

    /// The engine period the stream runs with, in microseconds.
    pub fn period_us(&self) -> u32 {
        self.period_us
    }
}

impl Drop for GameStream {
    fn drop(&mut self) {
        // SAFETY: the event is open as long as `self.stop` is held.
        let _ = unsafe { SetEvent(self.stop.0) };
        // A thread stuck in a driver call is left behind rather than waited for;
        // it holds its own reference to the event.
        if self.done.recv_timeout(STOP_TIMEOUT) == Err(RecvTimeoutError::Disconnected) {
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

fn stream_thread<M, F, E>(
    name: &str,
    stop: &Event,
    make_fill: M,
    on_error: E,
    ready: Sender<Result<u32, String>>,
    _done: Sender<()>,
) where
    M: FnOnce(u32, usize) -> F,
    F: FnMut(&mut [f32]),
    E: FnOnce(),
{
    // Declared first, so COM outlives the stream's interfaces.
    let _com = ComGuard::new();
    let _priority = ProAudio::join();
    let stream = match Stream::open(name) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut fill = make_fill(stream.rate, stream.channels);
    // "Started" is reported from the first buffer event, so a stream that cannot
    // start at all is still a start error and the caller can fall back.
    let mut started = false;
    let result = catch_unwind(AssertUnwindSafe(|| {
        stream.run(stop, &mut |out| {
            if !started {
                started = true;
                let _ = ready.send(Ok(stream.period_us));
            }
            fill(out)
        })
    }));
    let failed = !matches!(result, Ok(Ok(())));
    if !started {
        let e = match result {
            Ok(Err(e)) => e,
            _ => t!("akış başlamadan durdu", "the stream stopped before it started").into(),
        };
        let _ = ready.send(Err(e));
    } else if failed {
        on_error();
    }
}

fn default_device_period_us(client: &IAudioClient) -> u32 {
    let mut hns = 0i64;
    // SAFETY: getter on an initialised client.
    let _ = unsafe { client.GetDevicePeriod(Some(&mut hns), None) };
    (hns.max(0) / 10) as u32
}

/// An initialised, not yet started loopback capture stream. Field order matches
/// release order.
struct LoopbackInternal {
    capture: IAudioCaptureClient,
    client: IAudioClient,
    ready: Event,
    channels: usize,
    rate: u32,
    period_us: u32,
}

impl LoopbackInternal {
    fn open(name: &str) -> Result<Self, String> {
        let dev = wincom::find_render_device(name)?.ok_or_else(|| tf!("cihaz bulunamadı: {name}", "device not found: {name}"))?;
        // SAFETY: activating a documented interface on an MMDevice.
        let client: IAudioClient = unsafe { dev.Activate(CLSCTX_ALL, None) }
            .map_err(|e| tf!("yakalama istemcisi açılamadı: {e}", "could not open the capture client: {e}"))?;
        // SAFETY: the client is live; the result is owned by `MixFormat`.
        let format = MixFormat(unsafe { client.GetMixFormat() }.map_err(|e| tf!("biçim okunamadı: {e}", "could not read the format: {e}"))?);
        let (rate, channels) = format.float_layout()?;
        // IAudioClient3::InitializeSharedAudioStream rejects LOOPBACK, so we use
        // standard Initialize; a GameStream keepalive already running on the same
        // sink endpoint lowers the shared engine period for this loopback too.
        // SAFETY: `format` is the live mix format; zero durations request the
        // engine's current shared period.
        unsafe {
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    0,
                    0,
                    format.0,
                    None,
                )
                .map_err(|e| tf!("yakalama akışı açılamadı: {e}", "could not open the capture stream: {e}"))?;
        }
        let period_us = match client.cast::<IAudioClient3>() {
            Ok(c3) => {
                let mut cur_format: *mut WAVEFORMATEX = std::ptr::null_mut();
                let mut cur_period = 0u32;
                // SAFETY: valid out-pointers on an initialised shared-mode client.
                let res = unsafe { c3.GetCurrentSharedModeEnginePeriod(&mut cur_format, &mut cur_period) };
                if !cur_format.is_null() {
                    // SAFETY: allocated by COM with CoTaskMemAlloc.
                    unsafe { CoTaskMemFree(Some(cur_format as *const _)) };
                }
                if res.is_ok() && cur_period > 0 {
                    (cur_period as u64 * 1_000_000 / rate as u64) as u32
                } else {
                    default_device_period_us(&client)
                }
            }
            Err(_) => default_device_period_us(&client),
        };
        let ready = Event::new()?;
        // SAFETY: calls on an initialised event-driven client; the event outlives it.
        let capture: IAudioCaptureClient = unsafe {
            client.SetEventHandle(ready.0).map_err(|e| tf!("olay bağlanamadı: {e}", "could not attach the event: {e}"))?;
            client.GetService().map_err(|e| tf!("yakalama hizmeti alınamadı: {e}", "could not get the capture service: {e}"))?
        };
        Ok(Self { capture, client, ready, channels, rate, period_us })
    }

    fn run(&self, stop: &Event, on_data: &mut dyn FnMut(&[f32])) -> Result<(), String> {
        let gone = |e: windows::core::Error| tf!("yakalama akışı koptu: {e}", "the capture stream broke off: {e}");
        // SAFETY: starting an initialised loopback client.
        unsafe { self.client.Start().map_err(gone)? };
        let handles = [stop.0, self.ready.0];
        let mut silent_buf: Vec<f32> = Vec::new();
        loop {
            // SAFETY: both handles stay open for the whole loop.
            let wait = unsafe { WaitForMultipleObjects(&handles, false, EVENT_TIMEOUT_MS) };
            if wait == WAIT_OBJECT_0 {
                return Ok(());
            }
            if wait != WAIT_TIMEOUT && wait.0 != WAIT_OBJECT_0.0 + 1 {
                return Err(t!("yakalama akışı beklenirken hata", "error while waiting for the capture stream").into());
            }
            loop {
                // SAFETY: getter on a started capture client.
                let packet = unsafe { self.capture.GetNextPacketSize() }.map_err(gone)?;
                if packet == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                // SAFETY: out-pointers are valid; buffer is released before next call.
                unsafe {
                    self.capture
                        .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                        .map_err(gone)?;
                }
                let samples = num_frames as usize * self.channels;
                if samples > 0 {
                    if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null() {
                        silent_buf.resize(samples, 0.0);
                        silent_buf[..samples].fill(0.0);
                        on_data(&silent_buf[..samples]);
                    } else {
                        // SAFETY: GetBuffer handed out `num_frames` of the f32 mix format
                        // (checked in `open`), valid until ReleaseBuffer.
                        let data = unsafe { std::slice::from_raw_parts(data_ptr as *const f32, samples) };
                        on_data(data);
                    }
                }
                // SAFETY: matches the preceding GetBuffer call.
                unsafe { self.capture.ReleaseBuffer(num_frames).map_err(gone)? };
            }
        }
    }
}

impl Drop for LoopbackInternal {
    fn drop(&mut self) {
        // SAFETY: stopping a client is valid whether or not it was started.
        let _ = unsafe { self.client.Stop() };
    }
}

/// A running event-driven WASAPI loopback capture stream. Dropping it stops the stream.
pub struct LoopbackStream {
    stop: Arc<Event>,
    done: Receiver<()>,
    handle: Option<JoinHandle<()>>,
    rate: u32,
    channels: usize,
    period_us: u32,
}

impl LoopbackStream {
    pub fn start<M, F, E>(name: &str, make_on_data: M, on_error: E) -> Result<Self, String>
    where
        M: FnOnce(u32, usize) -> F + Send + 'static,
        F: FnMut(&[f32]),
        E: FnOnce() + Send + 'static,
    {
        let stop = Arc::new(Event::new()?);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        let (name, thread_stop) = (name.to_string(), stop.clone());
        let handle = std::thread::Builder::new()
            .name("duoear-loopback".into())
            .spawn(move || loopback_thread(&name, &thread_stop, make_on_data, on_error, ready_tx, done_tx))
            .map_err(|e| tf!("yakalama iş parçacığı başlatılamadı: {e}", "could not start the capture thread: {e}"))?;
        let mut stream = LoopbackStream { stop, done, handle: Some(handle), rate: 0, channels: 0, period_us: 0 };
        match ready_rx.recv_timeout(LOOPBACK_START_TIMEOUT) {
            Ok(Ok((rate, channels, period_us))) => {
                stream.rate = rate;
                stream.channels = channels;
                stream.period_us = period_us;
                Ok(stream)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(t!("yakalama akışı zamanında başlamadı", "the capture stream did not start in time").into()),
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn period_us(&self) -> u32 {
        self.period_us
    }
}

impl Drop for LoopbackStream {
    fn drop(&mut self) {
        // SAFETY: the event is open as long as `self.stop` is held.
        let _ = unsafe { SetEvent(self.stop.0) };
        if self.done.recv_timeout(STOP_TIMEOUT) == Err(RecvTimeoutError::Disconnected) {
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

fn loopback_thread<M, F, E>(
    name: &str,
    stop: &Event,
    make_on_data: M,
    on_error: E,
    ready: Sender<Result<(u32, usize, u32), String>>,
    _done: Sender<()>,
) where
    M: FnOnce(u32, usize) -> F,
    F: FnMut(&[f32]),
    E: FnOnce(),
{
    let _com = ComGuard::new();
    let _priority = ProAudio::join();
    let stream = match LoopbackInternal::open(name) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut on_data = make_on_data(stream.rate, stream.channels);
    let mut started = false;
    let result = catch_unwind(AssertUnwindSafe(|| {
        stream.run(stop, &mut |data| {
            if !started {
                started = true;
                let _ = ready.send(Ok((stream.rate, stream.channels, stream.period_us)));
            }
            on_data(data);
        })
    }));
    let failed = !matches!(result, Ok(Ok(())));
    if !started {
        let e = match result {
            Ok(Err(e)) => e,
            _ => t!("yakalama akışı başlamadan durdu", "the capture stream stopped before it started").into(),
        };
        let _ = ready.send(Err(e));
    } else if failed {
        on_error();
    }
}
