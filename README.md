# DuoEar

**One ear on a wired headphone, the other on a Bluetooth hearing aid, both hearing your PC at the same moment.**

[![CI](https://github.com/kaanvega/duoear/actions/workflows/ci.yml/badge.svg)](https://github.com/kaanvega/duoear/actions/workflows/ci.yml)
&nbsp;·&nbsp; [Türkçe](README.tr.md) &nbsp;·&nbsp; [Technical details](docs/details.md)

<p align="center">
  <img src="docs/main.png" width="48%" alt="DuoEar main window: a 180 ms delay, a head seen from behind with sound running over it from both ears, one large dial and six round keys">
  <img src="docs/setup.png" width="48%" alt="DuoEar setup screen: a head drawn in outline, turned to show a hearing aid on its left ear, above a list of devices with L and R buttons">
</p>

<p align="center"><img src="docs/card.png" width="320" alt="A small card by the tray: the left ear lost its connection"></p>

If you wear a hearing aid in one ear and hear well with the other, Windows makes you choose: sound goes to the hearing aid or to the headphone. Play it on both and Bluetooth arrives late, so you hear everything twice. DuoEar plays to both and holds the wired side back until they match.

## What it does

- **Lives in the system tray.** Click the icon to open it, click again to close it. No taskbar button.
- **Tells you what is going on.** The icon moves with the sound and shows a lost hearing aid as an amber ring. When something changes while the window is closed, a small card says so and leaves by itself.
- **Sets the delay by ear.** Turn on the test tick and turn the dial until two ticks become one.
- **Remembers your devices.** Profiles keep a device for each ear, with its own delay and volumes.
- **Copes with disconnects.** If the hearing aid drops out, the headphone carries on without delay. When it returns, they line up again.
- **Knows classic Bluetooth from LE Audio.** Each has its own delay, and LE Audio gets a low latency stream. This part is new and has not been tried on LE Audio hardware yet.
- **Puts things back.** It switches the Windows output while it is on and restores yours when you turn it off.

## Requirements

- Windows 11 with the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/), which Windows 11 normally includes
- A wired headphone and a Bluetooth hearing aid or headphone
- One output you do not use, such as `Realtek Digital Output`

macOS builds, but nobody has used it on a real Mac yet.

## Getting started

Download the zip from [Releases](https://github.com/kaanvega/duoear/releases), extract it to a folder of your own and run `duoear.exe`. It is not signed yet, so Windows may warn you before the first start. You can also [build it yourself](docs/details.md#building).

1. Connect both devices and start DuoEar. The first time, it asks what is in each ear: drag a device onto that side of the head, or press its **L** or **R**.
2. Press the tick key. You hear one tick per second in each ear.
3. Turn the dial until you hear a single tick. With the hearing aid we tried, classic Bluetooth needed between 160 and 215 ms.
4. Press the lock key so nothing changes it by accident.

After that DuoEar stays in the tray. The gear next to the power switch holds the settings, such as starting with Windows. Right-click the tray icon to switch profiles or quit.

### Shortcuts

They work while the window is closed. Hold `Ctrl+Alt+Shift` and press:

| Key | Action |
|---|---|
| `Right` / `Left` | Delay ±5 ms |
| `Up` / `Down` | Delay ±1 ms |
| `T` | Test tick |
| `D` | DuoEar on or off |

## Good to know

- Sound in videos arrives as late as your Bluetooth link. DuoEar keeps your ears together, but it cannot make Bluetooth faster, so lips may be slightly off.
- If a program opens the hearing aid's microphone, classic Bluetooth drops to phone quality. Choose another microphone.
- DuoEar speaks English and Turkish and follows the language of Windows; you can also choose in the settings. Version 0.1.0 is in Turkish only.
- DuoEar is not a medical device and does not change your hearing aid's settings.

## Status

Early, with one user so far. Bug reports are welcome in [Issues](https://github.com/kaanvega/duoear/issues). Please include the output of `duoear-cli --list`.

## License

[MIT](LICENSE)
