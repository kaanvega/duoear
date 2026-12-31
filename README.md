<p align="center">
  <img src="docs/hero.png" alt="DuoEar: one sound, both ears, same moment. The app window shows a delay of 180 ms, a hearing aid on the left ear and a wired headphone on the right">
</p>

# DuoEar

**Hear your PC with both ears: one on a wired headphone, the other on a Bluetooth hearing aid, at the same moment.** A free, open source tray app for Windows 11.

<p align="center">
  <a href="https://github.com/kaanvega/duoear/releases/latest"><b>⬇ Download for Windows 11</b></a>
  &nbsp;·&nbsp; <a href="#getting-started">Getting started</a>
  &nbsp;·&nbsp; <a href="#questions">Questions</a>
  &nbsp;·&nbsp; <a href="docs/details.md">Technical details</a>
  &nbsp;·&nbsp; <a href="README.tr.md">Türkçe</a>
</p>

<p align="center">
  <a href="https://github.com/kaanvega/duoear/releases/latest"><img src="https://img.shields.io/github/v/release/kaanvega/duoear?label=release&color=2d8cff" alt="Latest release"></a>
  <a href="https://github.com/kaanvega/duoear/actions/workflows/ci.yml"><img src="https://github.com/kaanvega/duoear/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-3bd16f" alt="MIT license"></a>
</p>

If you wear a hearing aid in one ear and hear well with the other, Windows makes you choose: sound goes to the hearing aid or to the headphone. Play it on both and Bluetooth arrives late, so you hear everything twice.

<p align="center">
  <img src="docs/sync.png" alt="Without DuoEar the hearing aid plays 180 ms after the headphone. With DuoEar the headphone is held back 180 ms and both play together">
</p>

DuoEar plays to both and holds the wired side back until they match.

## Turn the dial until two ticks become one

<p align="center">
  <img src="docs/main.gif" width="420" alt="DuoEar at work: the dial turns from 0 to 180 ms, the lock key closes with a sweep of light, the channel key flips to stereo and the left ear gets louder">
</p>

No numbers to look up and nothing to measure. A test tick plays in each ear, you turn the dial until you hear a single tick, and you lock it.

## Drag a device onto an ear

<p align="center">
  <img src="docs/setup.gif" width="420" alt="Setup: a hearing aid is dragged onto the left ear of a drawn head and EarPods onto the right ear, the head turns to each ear, and Save lights up">
</p>

The first time, DuoEar asks what is in each ear. Profiles remember the devices, with their own delay and volumes.

## It keeps you posted

<p align="center">
  <img src="docs/card.gif" width="360" alt="A small card by the tray: the left ear disconnects, connects again and the card asks whether it is still one tick, then the delay is set to 200 ms on the card">
</p>

DuoEar lives in the system tray. When something changes while the window is closed, a small card says so and leaves by itself. The icon moves with the sound and shows a lost hearing aid as an amber ring.

## What it does

- **Shows every setting at a glance.** The ring of light round each key is its value: the delay, each ear's volume, mono or stereo.
- **Copes with disconnects.** If the hearing aid drops out, the headphone carries on without delay. When it returns, they line up again, and a card by the tray lets you check the delay.
- **Adds little delay of its own.** The safety buffer follows your PC, between 6 and 20 ms, and grows by itself if the sound ever drops out.
- **Can line up web video too.** An optional [browser extension](extensions/lip-sync/README.md) holds the picture back to match the sound. Experimental.
- **Knows classic Bluetooth from LE Audio.** Each has its own delay. LE Audio has not been tried on real hardware yet.
- **Puts things back.** It switches the Windows output while it is on and restores yours when you turn it off.

## Requirements

- Windows 11 with the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/), which Windows 11 normally includes
- A wired headphone and a Bluetooth hearing aid or headphone
- One output you do not use, such as an optical output or a virtual cable. DuoEar picks it, or asks

macOS builds, but nobody has used it on a real Mac yet.

## Getting started

Download the zip from [Releases](https://github.com/kaanvega/duoear/releases/latest), extract it to a folder of your own and run `duoear.exe`. It is not signed yet, so Windows may warn you before the first start. You can also [build it yourself](docs/details.md#building).

1. Connect both devices and start DuoEar. The first time, it asks what is in each ear: drag a device onto that side of the head, or press its **L** or **R**.
2. Press the tick key. You hear one tick per second in each ear.
3. Turn the dial until you hear a single tick. With the hearing aid we tried, classic Bluetooth needed between 160 and 215 ms.
4. Press the lock key so nothing changes it by accident.

**Does setup ask which output Windows should play into?** DuoEar found no silent output to take by itself. Pick one you do not listen to, such as a monitor without speakers. You can change it later behind the gear, under **Advanced**, **Sound source**.

After that DuoEar stays in the tray. The gear next to the power switch holds the settings, such as starting with Windows. Right-click the tray icon to switch profiles or quit.

### Shortcuts

They work while the window is closed. Hold `Ctrl+Alt+Shift` and press:

| Key | Action |
|---|---|
| `Right` / `Left` | Delay ±5 ms |
| `Up` / `Down` | Delay ±1 ms |
| `T` | Test tick |
| `D` | DuoEar on or off |

## Questions

**Can't Windows 11 do this by itself?** Its shared audio feature sends sound to two LE Audio devices. It does not cover a wired headphone together with a Bluetooth device.

**Does it work with my hearing aid?** It should if Windows lists the hearing aid as a sound output. DuoEar has been tuned with one hearing aid over classic Bluetooth so far, so [tell us how yours does](https://github.com/kaanvega/duoear/issues).

**What about ordinary Bluetooth headphones?** DuoEar treats every Bluetooth output the same way, so a Bluetooth headphone or earbud can take the hearing aid's place.

**Does it send anything anywhere?** No. Sound is processed on your PC, and there is no account and no telemetry.

## Good to know

- Sound in videos arrives as late as your Bluetooth link. DuoEar keeps your ears together, but it cannot make Bluetooth faster, so lips may be slightly off. In a browser, the [video extension](extensions/lip-sync/README.md) can make up for it.
- If you hear dropouts, turn off **Low latency audio stream** in the settings.
- If a program opens the hearing aid's microphone, classic Bluetooth drops to phone quality. Choose another microphone.
- DuoEar speaks English and Turkish and follows the language of Windows; you can also choose in the settings.
- DuoEar is not a medical device and does not change your hearing aid's settings.

## Help it reach the next person

DuoEar is young, and it gets better with every ear that tries it.

- **Tried it?** Open an [issue](https://github.com/kaanvega/duoear/issues) with your device and the delay that worked. For a bug, press **Report a problem** at the end of the settings and paste what it copies.
- **Like it?** A star helps other people find it.
- **Know someone who hears differently in each ear?** Send them this page.

## License

[MIT](LICENSE)
