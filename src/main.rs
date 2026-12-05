//! DuoEar console prototype.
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

mod engine;
mod settings;

use anyhow::{anyhow, bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, DefaultStreamConfigError, SampleFormat, Stream, StreamConfig, SupportedStreamConfig};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal;
use engine::{Ctl, Queue, Reader};
use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
const DEFAULT_SRC: &str = "BlackHole";
#[cfg(target_os = "macos")]
const DEFAULT_A: &str = "External Headphones";
#[cfg(not(target_os = "macos"))]
const DEFAULT_SRC: &str = "Realtek Digital Output";
#[cfg(not(target_os = "macos"))]
const DEFAULT_A: &str = "EarPods";

struct Args {
    list: bool,
    src: String,
    a: String,
    b: String,
    seconds: Option<u64>,
    tick: bool,
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        list: false,
        src: DEFAULT_SRC.into(),
        a: DEFAULT_A.into(),
        b: "Phonak".into(),
        seconds: None,
        tick: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| anyhow!("{name} bir değer ister"));
        match arg.as_str() {
            "--list" => args.list = true,
            "--tick" => args.tick = true,
            "--src" => args.src = value("--src")?,
            "--a" => args.a = value("--a")?,
            "--b" => args.b = value("--b")?,
            "--seconds" => args.seconds = Some(value("--seconds")?.parse()?),
            other => bail!("bilinmeyen argüman: {other}"),
        }
    }
    Ok(args)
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

/// Finds a device (from `output_devices` or `input_devices`) whose name contains `needle`. The Bluetooth
/// "Hands-Free" endpoint is telephone quality, so it is only picked when asked
/// for by name.
fn find_device(devices: &[(String, Device)], needle: &str) -> Option<(String, Device)> {
    let needle_l = needle.to_lowercase();
    let wants_hf = needle_l.contains("hands-free");
    devices
        .iter()
        .find(|(name, _)| {
            let n = name.to_lowercase();
            n.contains(&needle_l) && (wants_hf || !n.contains("hands-free"))
        })
        .cloned()
}

fn output_config(device: &Device, name: &str) -> Result<StreamConfig> {
    f32_config(device.default_output_config(), name)
}

fn f32_config(cfg: Result<SupportedStreamConfig, DefaultStreamConfigError>, name: &str) -> Result<StreamConfig> {
    let cfg = cfg.with_context(|| format!("{name}: biçim okunamadı"))?;
    if cfg.sample_format() != SampleFormat::F32 {
        bail!("{name}: desteklenmeyen örnek biçimi {:?}", cfg.sample_format());
    }
    Ok(cfg.config())
}

fn log_err(what: &'static str) -> impl FnMut(cpal::StreamError) + Send + 'static {
    move |e| eprintln!("\r\n[{what}] ses akışı hatası: {e}")
}

fn describe(cfg: Result<SupportedStreamConfig, DefaultStreamConfigError>) -> String {
    cfg.map(|c| format!("{} Hz, {} kanal, {:?}", c.sample_rate().0, c.channels(), c.sample_format()))
        .unwrap_or_else(|e| format!("biçim okunamadı: {e}"))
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
        anyhow!("kaynak (yutak) giriş cihazı bulunamadı: {needle} (BlackHole 2ch kurulu mu? `brew install blackhole-2ch`)")
    })?;
    let cfg = f32_config(dev.default_input_config(), &name)?;
    Ok((dev, cfg))
}

fn build_output(
    idx: usize,
    name: &str,
    device: &Device,
    src_rate: u32,
    queue: Queue,
    ctl: Arc<Ctl>,
) -> Result<Stream> {
    let cfg = output_config(device, name)?;
    let mut reader = Reader::new(idx, src_rate, cfg.sample_rate.0, cfg.channels as usize);
    let stream = device.build_output_stream(
        &cfg,
        move |out: &mut [f32], _| reader.fill(out, &queue, &ctl),
        log_err("çıkış"),
        None,
    )?;
    stream.play()?;
    Ok(stream)
}

fn main() -> Result<()> {
    let args = parse_args()?;
    let devices = output_devices()?;

    if args.list {
        println!("Çıkış cihazları:");
        for (name, d) in &devices {
            println!("  {name}  [{}]", describe(d.default_output_config()));
        }
        println!("Giriş cihazları:");
        for (name, d) in &input_devices()? {
            println!("  {name}  [{}]", describe(d.default_input_config()));
        }
        return Ok(());
    }

    let (src_name, src_dev) = find_device(&devices, &args.src).ok_or_else(|| {
        if cfg!(target_os = "macos") {
            anyhow!("kaynak (yutak) cihaz bulunamadı: {} (BlackHole 2ch kurulu mu? `brew install blackhole-2ch`)", args.src)
        } else {
            anyhow!("kaynak (yutak) cihaz bulunamadı: {}", args.src)
        }
    })?;
    let (a_name, a_dev) = find_device(&devices, &args.a)
        .ok_or_else(|| anyhow!("A (kablolu) cihaz bulunamadı: {}", args.a))?;
    let b = find_device(&devices, &args.b);
    if a_name == src_name || b.as_ref().is_some_and(|(n, _)| *n == src_name) {
        bail!("yutak cihaz aynı zamanda çıkış olamaz (ses sonsuz döngüye girer)");
    }

    // Keep-alive/tick config (sink output side) and capture config (may differ on macOS).
    let ka_cfg = output_config(&src_dev, &src_name)?;
    let ka_rate = ka_cfg.sample_rate.0;
    let ka_ch = ka_cfg.channels as usize;
    let (cap_dev, cap_cfg) = capture_source(&src_dev, &ka_cfg, &args.src)?;
    // The queues hold audio at the capture rate, so the Readers resample from it.
    let src_rate = cap_cfg.sample_rate.0;
    let cap_ch = cap_cfg.channels as usize;

    let ctl = Arc::new(Ctl::default());
    settings::load().apply(&ctl);
    if args.tick {
        ctl.tick.store(true, Relaxed);
    }

    let new_queue = || -> Queue { Arc::new(Mutex::new(VecDeque::with_capacity(src_rate as usize))) };
    let mut queues = vec![new_queue()];
    let mut streams = Vec::new();

    streams.push(build_output(0, &a_name, &a_dev, src_rate, queues[0].clone(), ctl.clone())?);
    println!("Yutak   : {src_name} ({src_rate} Hz)");
    println!("A kablo : {a_name}");
    match &b {
        Some((b_name, b_dev)) => {
            queues.push(new_queue());
            streams.push(build_output(1, b_name, b_dev, src_rate, queues[1].clone(), ctl.clone())?);
            println!("B BT    : {b_name}");
        }
        None => println!("B BT    : '{}' bağlı değil, yalnız A çalıyor", args.b),
    }

    // Keep-alive + test tick, played into the sink itself.
    let ka_ctl = ctl.clone();
    let mut ka_frame: u64 = 0;
    let keepalive = src_dev.build_output_stream(
        &ka_cfg,
        move |out: &mut [f32], _| {
            let tick = ka_ctl.tick.load(Relaxed);
            for frame in out.chunks_mut(ka_ch) {
                let s = if tick { engine::tick_sample(ka_frame, ka_rate) } else { 0.0 };
                frame.fill(s);
                ka_frame += 1;
            }
        },
        log_err("yutak"),
        None,
    )?;
    keepalive.play()?;

    // Capture of the sink (loopback on Windows, BlackHole input on macOS).
    let cap_queues = queues.clone();
    let max_len = src_rate as usize * 2;
    let capture = cap_dev.build_input_stream(
        &cap_cfg,
        move |data: &[f32], _| {
            for q in &cap_queues {
                let mut q = q.lock().unwrap();
                for frame in data.chunks_exact(cap_ch) {
                    let l = frame[0];
                    let r = if cap_ch > 1 { frame[1] } else { l };
                    q.push_back([l, r]);
                }
                let excess = q.len().saturating_sub(max_len);
                q.drain(..excess);
            }
        },
        log_err("yakalama"),
        None,
    )?;
    capture.play()?;

    println!();
    println!("Sol/Sağ ok: gecikme -/+ 5 ms   Aşağı/Yukarı: -/+ 1 ms   (artı = kablolu bekler)");
    println!("M: mono/stereo   T: test tık   [ ]: kablolu ses   ; ': BT ses   Q: çıkış");
    println!();

    let run = ui_loop(&ctl, queues.len(), args.seconds);
    if args.seconds.is_none() {
        settings::Settings::from_ctl(&ctl).save();
    }
    drop((capture, keepalive, streams));
    run
}

fn ui_loop(ctl: &Ctl, outputs: usize, seconds: Option<u64>) -> Result<()> {
    let interactive = seconds.is_none();
    if interactive {
        terminal::enable_raw_mode()?;
    }
    let started = Instant::now();
    let result = (|| -> Result<()> {
        loop {
            if let Some(s) = seconds {
                if started.elapsed() >= Duration::from_secs(s) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(1000));
            } else if event::poll(Duration::from_millis(200))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press && !handle_key(ctl, k.code) {
                        return Ok(());
                    }
                }
            }
            print_status(ctl, outputs, interactive)?;
        }
    })();
    if interactive {
        terminal::disable_raw_mode()?;
    }
    println!();
    result
}

/// Returns false when the user asked to quit.
fn handle_key(ctl: &Ctl, code: KeyCode) -> bool {
    let nudge = |d: i32| {
        let v = (ctl.offset_ms.load(Relaxed) + d).clamp(-1000, 1000);
        ctl.offset_ms.store(v, Relaxed);
    };
    let vol = |i: usize, d: i32| {
        let v = (ctl.vol[i].load(Relaxed) + d).clamp(0, 200);
        ctl.vol[i].store(v, Relaxed);
    };
    match code {
        KeyCode::Right => nudge(5),
        KeyCode::Left => nudge(-5),
        KeyCode::Up => nudge(1),
        KeyCode::Down => nudge(-1),
        KeyCode::Char('m') | KeyCode::Char('M') => {
            ctl.mono.fetch_xor(true, Relaxed);
        }
        KeyCode::Char('t') | KeyCode::Char('T') => {
            ctl.tick.fetch_xor(true, Relaxed);
        }
        KeyCode::Char(']') => vol(0, 5),
        KeyCode::Char('[') => vol(0, -5),
        KeyCode::Char('\'') => vol(1, 5),
        KeyCode::Char(';') => vol(1, -5),
        KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => return false,
        _ => {}
    }
    true
}

fn print_status(ctl: &Ctl, outputs: usize, same_line: bool) -> Result<()> {
    let mut line = format!(
        "gecikme {:+5} ms | {} | tık {} | ses A {:3}% B {:3}%",
        ctl.offset_ms.load(Relaxed),
        if ctl.mono.load(Relaxed) { "mono  " } else { "stereo" },
        if ctl.tick.load(Relaxed) { "açık  " } else { "kapalı" },
        ctl.vol[0].load(Relaxed),
        ctl.vol[1].load(Relaxed),
    );
    for i in 0..outputs {
        line += &format!(
            " | {} kuyruk {:4} ms {:+5} ppm tepe {:3}%",
            ["A", "B"][i],
            ctl.queue_ms[i].load(Relaxed),
            ctl.ppm[i].load(Relaxed),
            ctl.peak[i].swap(0, Relaxed),
        );
    }
    let mut out = std::io::stdout();
    if same_line {
        write!(out, "\r{line}   ")?;
    } else {
        writeln!(out, "{line}")?;
    }
    out.flush()?;
    Ok(())
}
