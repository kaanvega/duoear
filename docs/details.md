# DuoEar in detail

The [README](../README.md) covers everyday use. This page covers the parts underneath.

## Signal path

```
Windows audio ──> sink output ──loopback──> DuoEar ──┬── delayed ──> wired headphone
                 (nobody listens)                    └── at once ──> Bluetooth hearing aid
```

1. Windows plays into an output nobody listens to, the *sink*. When you save the first setup, DuoEar takes an optical (S/PDIF) output or a virtual cable that is in neither ear. Speakers and displays can be heard, so it never takes one without asking.
2. DuoEar records that output through WASAPI loopback and plays it on both real devices.
3. Bluetooth is late, so the wired side is held back by the delay you set. If the wired side is the late one, use a negative delay.
4. Two devices never run at exactly the same speed. DuoEar follows the drift by changing playback speed by at most 0.5 %.

DuoEar's own safety buffer adds between 6 and 20 ms; the rest of the delay belongs to the Bluetooth link. Its size follows the period at which the sink delivers audio. A dropout makes it 2 ms larger, and 30 seconds without one make it 1 ms smaller again. Both ears share one buffer size, so a change never shifts them against each other. On the PC we measured, `Realtek Digital Output` ran at 10 ms and the buffer settled at 13.5 ms.

This needs the **Low latency audio stream** setting, which is on by default. With it, DuoEar opens the outputs and the sink with the shortest period Windows offers and falls back to normal streams, and to a fixed 20 ms, where that is refused. If you hear dropouts, turn it off.

## Bluetooth: classic and LE Audio

Windows uses either classic Bluetooth or LE Audio for a device, never both at once. DuoEar works out which one an output uses and treats them differently.

| | Classic (A2DP) | LE Audio |
|---|---|---|
| Lost link | Windows keeps the output open and the sound goes nowhere, so DuoEar asks the Bluetooth API about once a second | Windows closes the output itself |
| Delay | Its own calibrated value | Its own calibrated value |

Each profile remembers one delay per link type. Until you calibrate LE Audio, the classic value is used. It will most likely be too long, so the display asks you to set the delay again.

**Status:** LE Audio support is covered by unit tests only. It has not been tried with an LE Audio device yet. Microsoft documents that game audio gets a low latency link and media playback gets a high reliability one. That a game stream from DuoEar triggers the first is our reading of that document, not something we measured. If it causes dropouts, turn off **Low latency audio stream** in the settings (the gear next to the power switch).

### What your PC needs for LE Audio

- Windows 11 22H2 or later.
- A Bluetooth adapter **and** a driver with LE Audio support. A Bluetooth 5.2 or later label is not enough on its own.
- A headphone or hearing aid that offers LE Audio to computers. Some hearing aids receive Auracast but still stream from a PC over classic Bluetooth.

### Auracast and Windows shared audio

DuoEar does not send Auracast broadcasts. We found no public Windows API that lets an ordinary app start one. The *shared audio* feature in Windows sends sound to two LE Audio devices. It does not cover a wired headphone plus a Bluetooth device, which is what DuoEar is for.

## When a device goes away

- Neither ear has to be connected at start. A missing device shows as not connected and starts playing when it returns. Devices are scanned about once a second.
- While one ear is missing, the other plays with no added delay.
- If the sink is missing, DuoEar shows an error and keeps looking for it.

## The delay after a reconnect

When a Bluetooth ear returns while the window is closed, the card by the tray offers a check with the test tick. We do not know yet how much the delay really differs between connections, so DuoEar keeps a record on your PC.

`%APPDATA%\duoear\delays.csv` holds the last 500 lines: `time,device,link,delay_ms,how`. `how` is `connected` (the ear started playing, with the delay in effect), `changed` (you set another delay) or `confirmed` (you pressed the check mark on the card). Nothing is sent anywhere. You can delete the file.

## The Windows default output

While DuoEar is on, it makes the sink the default output for the Console and Multimedia roles. When you turn it off or quit, it gives the previous default back, unless you picked another device in the meantime. The Communications role is never changed.

- The previous device is written to `%APPDATA%\duoear\default_device.txt` first. If the program crashes, the next start restores it from there.
- Windows has no public API for this. DuoEar uses the undocumented `IPolicyConfig` interface. If a Windows update breaks it, an error appears and audio keeps working once you choose the sink by hand.
- The volume and mute keys act on the sink, and both ears follow.

You can turn this off, or choose another sink, in the settings (the gear next to the power switch).

## Video lip-sync bridge

Sound reaches your ears later than the picture reaches your eyes. DuoEar can tell a browser extension by how much, and the extension holds web video back to match. See [extensions/lip-sync](../extensions/lip-sync/README.md) for how to install it.

- It is off until you turn on **Video lip-sync bridge** in the settings.
- While on, DuoEar answers `GET http://127.0.0.1:41920/status` with a small JSON object: on or off, the delay, the buffer and the name of the profile. Only programs on the same PC can reach it.
- It sends no CORS header and refuses requests that do not name `127.0.0.1` or `localhost`, so a website cannot read it.
- The delay it reports is your delay plus the buffer, and 0 while DuoEar is off or one ear is missing.

## Program options

`duoear.exe` (tray app):

| Option | Effect |
|---|---|
| `--show` | Open the window at start |
| `--log` | Write events to `%APPDATA%\duoear\duoear-gui.log` |
| `--exit-after N` | Quit normally after N seconds |
| `--tick` | Start with the test tick on |

`duoear-cli.exe` (console):

| Option | Effect |
|---|---|
| `--list` | List devices, their format and their connection type |
| `--src`, `--a`, `--b` | Choose sink, wired and Bluetooth device by part of the name (not saved) |
| `--manage-default`, `--no-manage-default` | Turn default output handling on or off (off by default here) |
| `--game-stream` | Use the low latency stream whatever the setting says |
| `--tick` | Start with the test tick on |
| `--seconds N` | Quit after N seconds |

Console keys: `Left/Right` ±5 ms, `Down/Up` ±1 ms, `T` tick, `M` mono/stereo, `[ ]` wired volume, `; '` Bluetooth volume, `Q` quit.

## Settings file

`%APPDATA%\duoear\settings.txt` on Windows, `~/Library/Application Support/duoear/settings.txt` on macOS. One `key=value` per line. Unknown or damaged lines are ignored.

| Key | Meaning |
|---|---|
| `offset_ms`, `offset_le_ms` | Delay over classic Bluetooth and over LE Audio |
| `mono`, `vol_a`, `vol_b` | Channel mode, wired and Bluetooth volume |
| `device_src`, `device_a`, `device_b` | Parts of the device names. An empty `device_b` means no Bluetooth device |
| `manage_default_device`, `enabled`, `locked` | Default output handling, on/off, delay lock |
| `le_low_latency` | Low latency audio stream, for every output (the name is from when it was LE Audio only) |
| `lip_sync_bridge` | Local bridge for the browser extension, off by default |
| `tray_live`, `tray_notes` | Moving tray icon, cards by the tray |
| `language` | `auto` (the language of Windows), `en` or `tr` |
| `active_profile`, `profile.<id>.*` | Saved profiles, at most eight |

## macOS

macOS builds and passes the tests in CI, but it has never been used on a real Mac.

1. Install [BlackHole 2ch](https://github.com/ExistentialAudio/BlackHole), which plays the role of the sink: `brew install blackhole-2ch`. Restart the Mac if it does not show up.
2. Choose **BlackHole 2ch** as the output in Sound settings.
3. Run `cargo run --release --bin duoear-cli`. Allow microphone access when asked, because recording BlackHole counts as input.
4. The wired device is expected to be called `External Headphones`. Use `--a` for another one.

The volume keys do not work while BlackHole is the output. Link type detection and default output handling are Windows only.

## Building

```
cargo test
cargo build --release
```

- **Windows, MSVC toolchain:** nothing else is needed. This is what CI uses.
- **Windows, GNU toolchain:** MinGW's `dlltool` must be on `PATH` (winget: `BrechtSanders.WinLibs.POSIX.UCRT`), and `WebView2Loader.dll` must stay next to the exe. The build script copies it there.
- **macOS:** a normal Rust installation is enough.

The code is a library (`duoear`, entry point `duoear::Session`) with two front ends: the tray app in `src/bin/duoear` and the console in `src/bin/duoear-cli.rs`. The window is one HTML file, `ui/index.html`. Open it in a browser to see it with made-up data, in English with `?lang=en`.

Every text stands in the code in both languages, side by side: `t!("Kapalı", "Off")` in Rust, `T('Kapalı', 'Off')` in the page.
