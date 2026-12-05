//! DuoEar console prototype.
//!
//! Windows audio goes to an unused "sink" output device. We capture that device
//! (WASAPI loopback) and replay it on two real outputs:
//!   A = wired headphone (right ear), delayed so it matches
//!   B = Bluetooth hearing aid (left ear), which is the slow one.
//!
//! A silent stream is kept open on the sink so loopback never stalls; the test
//! tick is played into that same stream, so it travels the same path as all
//! other audio.

mod engine;
mod settings;

use anyhow::{anyhow, bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream, StreamConfig};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal;
use engine::{Ctl, Queue, Reader};
use std::collections::VecDeque;
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
        src: "Realtek Digital Output".into(),
        a: "EarPods".into(),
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

/// Finds an output device whose name contains `needle`. The Bluetooth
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

fn f32_config(device: &Device, name: &str) -> Result<StreamConfig> {
    let cfg = device
        .default_output_config()
        .with_context(|| format!("{name}: biçim okunamadı"))?;
    if cfg.sample_format() != SampleFormat::F32 {
        bail!("{name}: desteklenmeyen örnek biçimi {:?}", cfg.sample_format());
    }
    Ok(cfg.config())
}

fn log_err(what: &'static str) -> impl FnMut(cpal::StreamError) + Send + 'static {
    move |e| eprintln!("\r\n[{what}] ses akışı hatası: {e}")
}

fn build_output(
    idx: usize,
    name: &str,
    device: &Device,
    src_rate: u32,
    queue: Queue,
    ctl: Arc<Ctl>,
) -> Result<Stream> {
    let cfg = f32_config(device, name)?;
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
            let fmt = d
                .default_output_config()
                .map(|c| format!("{} Hz, {} kanal, {:?}", c.sample_rate().0, c.channels(), c.sample_format()))
                .unwrap_or_else(|e| format!("biçim okunamadı: {e}"));
            println!("  {name}  [{fmt}]");
        }
        return Ok(());
    }

    let (src_name, src_dev) = find_device(&devices, &args.src)
        .ok_or_else(|| anyhow!("kaynak (yutak) cihaz bulunamadı: {}", args.src))?;
    let (a_name, a_dev) = find_device(&devices, &args.a)
        .ok_or_else(|| anyhow!("A (kablolu) cihaz bulunamadı: {}", args.a))?;
    let b = find_device(&devices, &args.b);
    if a_name == src_name || b.as_ref().is_some_and(|(n, _)| *n == src_name) {
        bail!("yutak cihaz aynı zamanda çıkış olamaz (ses sonsuz döngüye girer)");
    }

    let src_cfg = f32_config(&src_dev, &src_name)?;
    let src_rate = src_cfg.sample_rate.0;
    let src_ch = src_cfg.channels as usize;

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
        &src_cfg,
        move |out: &mut [f32], _| {
            let tick = ka_ctl.tick.load(Relaxed);
            for frame in out.chunks_mut(src_ch) {
                let s = if tick { engine::tick_sample(ka_frame, src_rate) } else { 0.0 };
                frame.fill(s);
                ka_frame += 1;
            }
        },
        log_err("yutak"),
        None,
    )?;
    keepalive.play()?;

    // Loopback capture of the sink.
    let cap_queues = queues.clone();
    let max_len = src_rate as usize * 2;
    let capture = src_dev.build_input_stream(
        &src_cfg,
        move |data: &[f32], _| {
            for q in &cap_queues {
                let mut q = q.lock().unwrap();
                for frame in data.chunks_exact(src_ch) {
                    let l = frame[0];
                    let r = if src_ch > 1 { frame[1] } else { l };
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
