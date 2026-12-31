//! DuoEar console front end, a thin layer over the `duoear` backend.
//!
//! Keys and behaviour are those of the original prototype; all audio work
//! (devices, hot-plug, delay) happens in `duoear::Session`.

use anyhow::{anyhow, bail, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal;
use duoear::bridge::{BridgeServer, BridgeSnapshot};
use duoear::session::describe_devices;
use duoear::source::pick_source;
use duoear::settings;
use duoear::transport::{render_transports, transport_of, uses_classic_link};
use duoear::{t, tf};
use duoear::{Ctl, Session, SessionConfig, Status};
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

struct Args {
    help: bool,
    version: bool,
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
    let mut args = Args {
        help: false,
        version: false,
        list: false,
        src: None,
        a: None,
        b: None,
        seconds: None,
        tick: false,
        manage_default: None,
        game_stream: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| anyhow!("{}", tf!("{name} bir değer ister", "{name} needs a value")));
        match arg.as_str() {
            "-h" | "--help" => args.help = true,
            "-V" | "--version" => args.version = true,
            "--list" => args.list = true,
            "--tick" => args.tick = true,
            "--game-stream" => args.game_stream = true,
            "--manage-default" => args.manage_default = Some(true),
            "--no-manage-default" => args.manage_default = Some(false),
            "--src" => args.src = Some(value("--src")?),
            "--a" => args.a = Some(value("--a")?),
            "--b" => args.b = Some(value("--b")?),
            "--seconds" => args.seconds = Some(value("--seconds")?.parse()?),
            other => bail!("{}", tf!("bilinmeyen argüman: {other} (--help ile seçenekleri görün)", "unknown argument: {other} (see --help)")),
        }
    }
    Ok(args)
}

fn print_help() {
    println!("duoear-cli {}", env!("CARGO_PKG_VERSION"));
    println!("{}", tf!("Kullanım: duoear-cli [SEÇENEKLER]", "Usage: duoear-cli [OPTIONS]"));
    println!();
    println!("{}", tf!("Seçenekler:", "Options:"));
    println!("{}", tf!("  --list                 Çıkış/giriş cihazlarını ve bağlantı türlerini listele", "  --list                 List output and input devices and how they are connected"));
    println!("{}", tf!("  --src <AD>             Ses kaynağı (yutak) cihaz adı parçası", "  --src <NAME>           Part of the name of the sound source"));
    println!("{}", tf!("  --a <AD>               Sağ kulak (kablolu) cihaz adı parçası", "  --a <NAME>             Part of the name of the right ear's device (wired)"));
    println!("{}", tf!("  --b <AD>               Sol kulak (Bluetooth) cihaz adı parçası", "  --b <NAME>             Part of the name of the left ear's device (Bluetooth)"));
    println!("{}", tf!("  --manage-default       Windows varsayılan çıkışını oturum boyunca yutağa al", "  --manage-default       Make the sound source the Windows default output while running"));
    println!("{}", tf!("  --no-manage-default    Windows varsayılan çıkışını değiştirme", "  --no-manage-default    Leave the Windows default output alone"));
    println!("{}", tf!("  --game-stream          Ayar ne olursa olsun düşük gecikmeli WASAPI akışı dene", "  --game-stream          Force the low latency WASAPI stream regardless of setting"));
    println!("{}", tf!("  --tick                 Test tıkı açık başlat", "  --tick                 Start with the test tick on"));
    println!("{}", tf!("  --seconds <N>          N saniye çalışıp çık (etkileşimsiz)", "  --seconds <N>          Run for N seconds, then quit (no keys)"));
    println!("{}", tf!("  -V, --version          Sürümü yazdır", "  -V, --version          Print the version"));
    println!("{}", tf!("  -h, --help             Bu yardımı göster", "  -h, --help             Print this help"));
}

fn main() -> Result<()> {
    settings::load().language.apply();
    let args = parse_args()?;

    if args.help {
        print_help();
        return Ok(());
    }
    if args.version {
        println!("duoear-cli {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    if args.list {
        let (outs, ins) = describe_devices()?;
        println!("{}", tf!("Çıkış cihazları:", "Output devices:"));
        let paired = duoear::bluetooth::paired_devices();
        let transports = render_transports();
        for (name, line) in outs {
            let transport = transport_of(&transports, &name);
            let line = match transport {
                Some(t) => format!("{line}  {t}"),
                None => line,
            };
            // The classic link state says nothing about LE Audio or ambiguous dual-mode outputs.
            let link = duoear::bluetooth::link_state(&name, &paired).filter(|_| uses_classic_link(transport));
            match link {
                Some(true) => println!("{}", tf!("  {line}  Bluetooth: bağlı", "  {line}  Bluetooth: connected")),
                Some(false) => println!("{}", tf!("  {line}  Bluetooth: bağlı değil", "  {line}  Bluetooth: not connected")),
                None => println!("  {line}"),
            }
        }
        println!("{}", tf!("Giriş cihazları:", "Input devices:"));
        for line in ins {
            println!("  {line}");
        }
        let defaults = duoear::default_device::default_outputs();
        if !defaults.is_empty() {
            println!("{}", tf!("Varsayılan çıkışlar:", "Default outputs:"));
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
    choose_missing(&mut config, &saved);

    let bridge = if saved.lip_sync_bridge {
        BridgeServer::start(duoear::bridge::DEFAULT_PORT).ok()
    } else {
        None
    };
    let profile_name = saved.active().map(|p| p.name.clone());

    let session = Session::start(config);
    let ctl = session.ctl();
    if args.tick {
        ctl.tick.store(true, Relaxed);
    }
    if let Some(b) = &bridge {
        b.update(BridgeSnapshot::from_live(
            true,
            ctl.a_active.load(Relaxed),
            ctl.b_active.load(Relaxed),
            ctl.effective_offset_ms(),
            ctl.cushion_ms(),
            ctl.le_active.load(Relaxed),
            profile_name.clone(),
        ));
    }

    let interactive = args.seconds.is_none();
    let mut shown = session.status();
    print_devices(&shown, "\n");

    println!();
    println!("{}", tf!("Sol/Sağ ok: gecikme -/+ 5 ms   Aşağı/Yukarı: -/+ 1 ms   (artı = kablolu bekler)", "Left/Right: delay -/+ 5 ms   Down/Up: -/+ 1 ms   (plus = the wired side waits)"));
    println!("{}", tf!("M: mono/stereo   T: test tık   [ ]: kablolu ses   ; ': BT ses   Q: çıkış", "M: mono/stereo   T: test tick   [ ]: wired volume   ; ': BT volume   Q: quit"));
    println!();

    let run = ui_loop(&session, &mut shown, args.seconds, bridge.as_ref(), profile_name.as_deref());
    if interactive && matches!(run, Ok(true)) {
        let mut s = settings::load();
        s.update_from_ctl(&ctl);
        s.save();
    }
    // Stops the streams and restores the default device before returning.
    drop(bridge);
    drop(session);
    run.map(|_| ())
}

/// Picks a source when none is set, and says what to pass for whatever is
/// still not chosen.
fn choose_missing(config: &mut SessionConfig, saved: &settings::Settings) {
    if config.src.trim().is_empty() {
        let outputs = duoear::list_output_devices();
        let mut ears = vec![config.a.as_str(), config.b.as_str()];
        ears.extend(saved.profiles.iter().flat_map(|p| [p.left.as_str(), p.right.as_str()]));
        let picked = pick_source(&outputs, &render_transports(), &duoear::bluetooth::paired_devices(), &ears)
            .map(String::from);
        match picked {
            Some(name) => {
                println!("{}", tf!("Ses kaynağı seçildi: {name} (değiştirmek için --src <AD>)", "Sound source chosen: {name} (--src <NAME> to change it)"));
                config.src = name;
            }
            None => println!("{}", tf!("Ses kaynağı yok: --src <AD> ile dinlemediğin bir çıkışı ver (--list adları gösterir)", "No sound source: pass --src <NAME> with an output you do not listen to (--list shows the names)")),
        }
    }
    if config.a.trim().is_empty() {
        println!("{}", tf!("Sağ kulak seçilmedi: --a <AD> ver", "No device for the right ear: pass --a <NAME>"));
    }
    if config.b.trim().is_empty() {
        println!("{}", tf!("Sol kulak seçilmedi: --b <AD> ver", "No device for the left ear: pass --b <NAME>"));
    }
}

fn print_devices(status: &Status, eol: &str) {
    let line = |label: &str, d: &duoear::DeviceStatus| {
        let name = d.name.as_deref().unwrap_or(&d.needle);
        print!("{label}: {name} ({})", d.state);
        match &d.game_stream {
            Some(Ok(us)) => print!("{}", tf!(" [düşük gecikmeli akış, {:.1} ms]", " [low latency stream, {:.1} ms]", *us as f64 / 1000.0)),
            Some(Err(e)) => print!("{}", tf!(" [düşük gecikmeli akış açılamadı: {e}]", " [low latency stream failed: {e}]")),
            None => {}
        }
        print!("{eol}");
    };
    line(t!("Yutak   ", "Source  "), &status.sink);
    line(t!("A kablo ", "A wired "), &status.a);
    line("B BT    ", &status.b);
    if status.default_device_managed {
        print!("{}", tf!("Varsayılan çıkış yutağa alındı, çıkışta geri verilecek{eol}", "The Windows output is taken over and given back on quit{eol}"));
    }
    if let Some(e) = &status.default_device_error {
        print!("{}", tf!("Varsayılan çıkış ayarlanamadı: {e}{eol}", "Could not set the default output: {e}{eol}"));
    }
}

/// Returns `Ok(true)` if the user changed any persisted calibration control.
fn ui_loop(
    session: &Session,
    shown: &mut Status,
    seconds: Option<u64>,
    bridge: Option<&BridgeServer>,
    profile_name: Option<&str>,
) -> Result<bool> {
    let ctl = session.ctl();
    let interactive = seconds.is_none();
    if interactive {
        terminal::enable_raw_mode()?;
    }
    let started = Instant::now();
    let mut changed = false;
    let result = (|| -> Result<()> {
        loop {
            if let Some(s) = seconds {
                if started.elapsed() >= Duration::from_secs(s) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(1000));
            } else if event::poll(Duration::from_millis(200))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press {
                        match handle_key(&ctl, k.code, k.modifiers) {
                            KeyOutcome::Quit => return Ok(()),
                            KeyOutcome::Changed => changed = true,
                            KeyOutcome::Unchanged => {}
                        }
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
            if let Some(b) = bridge {
                b.update(BridgeSnapshot::from_live(
                    true,
                    ctl.a_active.load(Relaxed),
                    ctl.b_active.load(Relaxed),
                    ctl.effective_offset_ms(),
                    ctl.cushion_ms(),
                    ctl.le_active.load(Relaxed),
                    profile_name.map(String::from),
                ));
            }
            print_status(&ctl, interactive)?;
        }
    })();
    if interactive {
        terminal::disable_raw_mode()?;
    }
    println!();
    result.map(|()| changed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyOutcome {
    Quit,
    Changed,
    Unchanged,
}

fn handle_key(ctl: &Ctl, code: KeyCode, modifiers: KeyModifiers) -> KeyOutcome {
    if modifiers.contains(KeyModifiers::CONTROL) && matches!(code, KeyCode::Char('c') | KeyCode::Char('C')) {
        return KeyOutcome::Quit;
    }
    let nudge = |d: i32| {
        let v = (ctl.effective_offset_ms() + d).clamp(-1000, 1000);
        ctl.set_effective_offset_ms(v);
    };
    let vol = |i: usize, d: i32| {
        let v = (ctl.vol[i].load(Relaxed) + d).clamp(0, 200);
        ctl.vol[i].store(v, Relaxed);
    };
    match code {
        KeyCode::Right => {
            nudge(5);
            KeyOutcome::Changed
        }
        KeyCode::Left => {
            nudge(-5);
            KeyOutcome::Changed
        }
        KeyCode::Up => {
            nudge(1);
            KeyOutcome::Changed
        }
        KeyCode::Down => {
            nudge(-1);
            KeyOutcome::Changed
        }
        KeyCode::Char('m') | KeyCode::Char('M') => {
            ctl.mono.fetch_xor(true, Relaxed);
            KeyOutcome::Changed
        }
        KeyCode::Char('t') | KeyCode::Char('T') => {
            ctl.tick.fetch_xor(true, Relaxed);
            KeyOutcome::Unchanged
        }
        KeyCode::Char(']') => {
            vol(0, 5);
            KeyOutcome::Changed
        }
        KeyCode::Char('[') => {
            vol(0, -5);
            KeyOutcome::Changed
        }
        KeyCode::Char('\'') => {
            vol(1, 5);
            KeyOutcome::Changed
        }
        KeyCode::Char(';') => {
            vol(1, -5);
            KeyOutcome::Changed
        }
        KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => KeyOutcome::Quit,
        _ => KeyOutcome::Unchanged,
    }
}

fn print_status(ctl: &Ctl, same_line: bool) -> Result<()> {
    let mut line = tf!("gecikme {:+5} ms{} | {} | tık {} | ses A {:3}% B {:3}%", "delay {:+5} ms{} | {} | tick {} | volume A {:3}% B {:3}%",
        ctl.effective_offset_ms(),
        if ctl.le_active.load(Relaxed) { " (LE)" } else { "" },
        if ctl.mono.load(Relaxed) { "mono  " } else { "stereo" },
        if ctl.tick.load(Relaxed) { t!("açık  ", "on ") } else { t!("kapalı", "off") },
        ctl.vol[0].load(Relaxed),
        ctl.vol[1].load(Relaxed),
    );
    for i in 0..2 {
        line += &tf!(" | {} kuyruk {:4} ms {:+5} ppm tepe {:3}%", " | {} queue {:4} ms {:+5} ppm peak {:3}%",
            ["A", "B"][i],
            ctl.queue_ms[i].load(Relaxed),
            ctl.ppm[i].load(Relaxed),
            ctl.peak[i].swap(0, Relaxed),
        );
    }
    let underruns = ctl.underruns.load(Relaxed);
    line += &tf!(" | tampon {:.1} ms", " | cushion {:.1} ms", ctl.cushion_ms());
    if underruns > 0 {
        line += &tf!(" (kesinti {})", " (underruns {})", underruns);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_c_and_q_quit_while_calibration_keys_mark_changed() {
        let ctl = Ctl::default();
        assert_eq!(handle_key(&ctl, KeyCode::Char('c'), KeyModifiers::CONTROL), KeyOutcome::Quit);
        assert_eq!(handle_key(&ctl, KeyCode::Char('C'), KeyModifiers::CONTROL), KeyOutcome::Quit);
        assert_eq!(handle_key(&ctl, KeyCode::Char('q'), KeyModifiers::NONE), KeyOutcome::Quit);
        assert_eq!(handle_key(&ctl, KeyCode::Esc, KeyModifiers::NONE), KeyOutcome::Quit);
        assert_eq!(handle_key(&ctl, KeyCode::Char('t'), KeyModifiers::NONE), KeyOutcome::Unchanged);
        assert!(ctl.tick.load(Relaxed));
        assert_eq!(handle_key(&ctl, KeyCode::Right, KeyModifiers::NONE), KeyOutcome::Changed);
        assert_eq!(ctl.effective_offset_ms(), 5);
    }
}
