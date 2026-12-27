//! DuoEar console front end, a thin layer over the `duoear` backend.
//!
//! Keys and behaviour are those of the original prototype; all audio work
//! (devices, hot-plug, delay) happens in `duoear::Session`.

use anyhow::{anyhow, bail, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal;
use duoear::session::describe_devices;
use duoear::settings;
use duoear::transport::{render_transports, transport_of};
use duoear::{Ctl, Session, SessionConfig, Status, Transport};
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

struct Args {
    list: bool,
    src: Option<String>,
    a: Option<String>,
    b: Option<String>,
    seconds: Option<u64>,
    tick: bool,
    manage_default: Option<bool>,
    /// Testing: the low-latency LE Audio stream on both outputs.
    game_stream: bool,
}

fn parse_args() -> Result<Args> {
    let mut args = Args { list: false, src: None, a: None, b: None, seconds: None, tick: false, manage_default: None, game_stream: false };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| anyhow!("{name} bir değer ister"));
        match arg.as_str() {
            "--list" => args.list = true,
            "--tick" => args.tick = true,
            "--game-stream" => args.game_stream = true,
            "--manage-default" => args.manage_default = Some(true),
            "--no-manage-default" => args.manage_default = Some(false),
            "--src" => args.src = Some(value("--src")?),
            "--a" => args.a = Some(value("--a")?),
            "--b" => args.b = Some(value("--b")?),
            "--seconds" => args.seconds = Some(value("--seconds")?.parse()?),
            other => bail!("bilinmeyen argüman: {other}"),
        }
    }
    Ok(args)
}

fn main() -> Result<()> {
    let args = parse_args()?;

    if args.list {
        let (outs, ins) = describe_devices()?;
        println!("Çıkış cihazları:");
        let paired = duoear::bluetooth::paired_devices();
        let transports = render_transports();
        for (name, line) in outs {
            let transport = transport_of(&transports, &name);
            let line = match transport {
                Some(t) => format!("{line}  {t}"),
                None => line,
            };
            // The classic link state says nothing about an LE Audio output.
            let link = duoear::bluetooth::link_state(&name, &paired).filter(|_| transport != Some(Transport::LeAudio));
            match link {
                Some(true) => println!("  {line}  Bluetooth: bağlı"),
                Some(false) => println!("  {line}  Bluetooth: bağlı değil"),
                None => println!("  {line}"),
            }
        }
        println!("Giriş cihazları:");
        for line in ins {
            println!("  {line}");
        }
        let defaults = duoear::default_device::default_outputs();
        if !defaults.is_empty() {
            println!("Varsayılan çıkışlar:");
            for d in defaults {
                println!("  {:<14} {}", d.role, d.name);
            }
        }
        return Ok(());
    }

    // Saved choices first, command line on top (the command line is not saved).
    let mut saved = settings::load();
    if let Some(v) = args.src {
        saved.src = v;
    }
    if let Some(v) = args.a {
        saved.a = v;
    }
    if let Some(v) = args.b {
        saved.b = v;
    }
    let mut config = SessionConfig::from(&saved);
    if let Some(m) = args.manage_default {
        config.manage_default_device = m;
    }
    config.force_game_stream = args.game_stream;

    let session = Session::start(config);
    let ctl = session.ctl();
    if args.tick {
        ctl.tick.store(true, Relaxed);
    }

    let interactive = args.seconds.is_none();
    let mut shown = session.status();
    print_devices(&shown, "\n");

    println!();
    println!("Sol/Sağ ok: gecikme -/+ 5 ms   Aşağı/Yukarı: -/+ 1 ms   (artı = kablolu bekler)");
    println!("M: mono/stereo   T: test tık   [ ]: kablolu ses   ; ': BT ses   Q: çıkış");
    println!();

    let run = ui_loop(&session, &mut shown, args.seconds);
    if interactive {
        let mut s = settings::load();
        s.update_from_ctl(&ctl);
        s.save();
    }
    // Stops the streams and restores the default device before returning.
    drop(session);
    run
}

fn print_devices(status: &Status, eol: &str) {
    let line = |label: &str, d: &duoear::DeviceStatus| {
        let name = d.name.as_deref().unwrap_or(&d.needle);
        print!("{label}: {name} ({})", d.state);
        match &d.game_stream {
            Some(Ok(us)) => print!(" [düşük gecikmeli akış, {:.1} ms]", *us as f64 / 1000.0),
            Some(Err(e)) => print!(" [düşük gecikmeli akış açılamadı: {e}]"),
            None => {}
        }
        print!("{eol}");
    };
    line("Yutak   ", &status.sink);
    line("A kablo ", &status.a);
    line("B BT    ", &status.b);
    if status.default_device_managed {
        print!("Varsayılan çıkış yutağa alındı, çıkışta geri verilecek{eol}");
    }
    if let Some(e) = &status.default_device_error {
        print!("Varsayılan çıkış ayarlanamadı: {e}{eol}");
    }
}

fn ui_loop(session: &Session, shown: &mut Status, seconds: Option<u64>) -> Result<()> {
    let ctl = session.ctl();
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
                    if k.kind == KeyEventKind::Press && !handle_key(&ctl, k.code) {
                        return Ok(());
                    }
                }
            }
            let now = session.status();
            if now != *shown {
                // A device appeared, vanished or failed: say so on its own lines.
                print!("{}", if interactive { "\r\n" } else { "" });
                print_devices(&now, if interactive { "\r\n" } else { "\n" });
                *shown = now;
            }
            print_status(&ctl, interactive)?;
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
        let v = (ctl.effective_offset_ms() + d).clamp(-1000, 1000);
        ctl.set_effective_offset_ms(v);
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

fn print_status(ctl: &Ctl, same_line: bool) -> Result<()> {
    let mut line = format!(
        "gecikme {:+5} ms{} | {} | tık {} | ses A {:3}% B {:3}%",
        ctl.effective_offset_ms(),
        if ctl.le_active.load(Relaxed) { " (LE)" } else { "" },
        if ctl.mono.load(Relaxed) { "mono  " } else { "stereo" },
        if ctl.tick.load(Relaxed) { "açık  " } else { "kapalı" },
        ctl.vol[0].load(Relaxed),
        ctl.vol[1].load(Relaxed),
    );
    for i in 0..2 {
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
