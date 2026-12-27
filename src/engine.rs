//! Delay, resampling and clock-drift correction for one output device.

use std::collections::VecDeque;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32};
use std::sync::{Arc, Mutex};

/// Stereo frames at the sink's sample rate, waiting to be played.
pub type Queue = Arc<Mutex<VecDeque<[f32; 2]>>>;

/// Safety buffer every output keeps by default (and the upper cap when adapting).
pub const CUSHION_MS: f64 = 20.0;
/// Lower bound for the adaptive safety buffer when low-latency streams run.
pub const MIN_CUSHION_MS: f64 = 6.0;
const CUSHION_STEP_TENTHS: i32 = 20; // +2.0 ms on underrun
const CUSHION_RELAX_TENTHS: i32 = 10; // -1.0 ms after clean playback
const CUSHION_MAX_TENTHS: i32 = 200; // 20.0 ms cap
/// Queue errors above this are fixed by jumping instead of by speed change.
const JUMP_MS: f64 = 40.0;
/// Largest speed change used to follow clock drift (0.5 %: inaudible).
const MAX_ADJ: f64 = 0.005;

/// Recommended shared cushion floor in ms for the given capture period.
pub fn recommended_cushion_ms(capture_period_us: Option<u32>, low_latency: bool) -> f64 {
    if !low_latency {
        return CUSHION_MS;
    }
    let Some(us) = capture_period_us else {
        return CUSHION_MS;
    };
    let ms = (us as f64 / 1000.0 + 3.5).clamp(MIN_CUSHION_MS, CUSHION_MS);
    (ms * 10.0).round() / 10.0
}

/// Live controls and read-outs shared between the UI and the audio threads.
/// Index 0 = output A (wired, right ear), 1 = output B (Bluetooth, left ear).
pub struct Ctl {
    /// Positive: A waits this many ms. Negative: B waits.
    /// This is the delay for classic (and unknown) outputs.
    pub offset_ms: AtomicI32,
    /// The delay while an LE Audio output plays, or [`Ctl::NO_LE_OFFSET`] when
    /// none was calibrated (then `offset_ms` applies there too).
    pub offset_le_ms: AtomicI32,
    /// Either playing output is LE Audio. Set by the audio thread, so the delay
    /// switches with no front end running.
    pub le_active: AtomicBool,
    pub mono: AtomicBool,
    pub tick: AtomicBool,
    pub vol: [AtomicI32; 2],
    pub queue_ms: [AtomicI32; 2],
    pub ppm: [AtomicI32; 2],
    pub peak: [AtomicI32; 2],
    /// Output A (wired) is currently playing. While it is not, B plays undelayed.
    pub a_active: AtomicBool,
    /// Output B (Bluetooth) is currently playing. While it is not, A plays with
    /// no added delay (only the cushion), because there is nothing to sync to.
    pub b_active: AtomicBool,
    /// Extra gain from the sink endpoint's state, in thousandths (1000 = unity,
    /// 0 = silent). The audio thread sets it to 0 while the sink endpoint is
    /// muted. The endpoint's volume LEVEL is deliberately not applied here:
    /// WASAPI loopback already follows it (measured), so applying it again would
    /// double the effect.
    pub sink_gain: AtomicI32,
    /// Peak of the captured source since the last read, in thousandths
    /// (0..=1000), taken before any volume, delay or sink gain. The capture
    /// callback raises it with `fetch_max`; a reader takes it with `swap(0)`.
    pub src_peak: AtomicI32,
    /// Shared safety buffer in tenths of a millisecond (both ears use the same
    /// value so adapting it never shifts the L/R offset).
    pub cushion_tenths: AtomicI32,
    /// Lower bound the adaptive cushion may relax down to, in tenths of a ms.
    pub cushion_min_tenths: AtomicI32,
    /// Count of mid-playback buffer underruns (rate-limited by each reader).
    pub underruns: AtomicU32,
}

impl Default for Ctl {
    fn default() -> Self {
        Self {
            offset_ms: AtomicI32::new(0),
            offset_le_ms: AtomicI32::new(Ctl::NO_LE_OFFSET),
            le_active: AtomicBool::new(false),
            mono: AtomicBool::new(true),
            tick: AtomicBool::new(false),
            vol: [AtomicI32::new(100), AtomicI32::new(100)],
            queue_ms: Default::default(),
            ppm: Default::default(),
            peak: Default::default(),
            a_active: AtomicBool::new(true),
            b_active: AtomicBool::new(true),
            sink_gain: AtomicI32::new(1000),
            src_peak: AtomicI32::new(0),
            cushion_tenths: AtomicI32::new(CUSHION_MAX_TENTHS),
            cushion_min_tenths: AtomicI32::new(CUSHION_MAX_TENTHS),
            underruns: AtomicU32::new(0),
        }
    }
}

impl Ctl {
    /// `offset_le_ms` value for "not calibrated".
    pub const NO_LE_OFFSET: i32 = i32::MIN;

    /// Current shared safety cushion in milliseconds.
    pub fn cushion_ms(&self) -> f64 {
        self.cushion_tenths.load(Relaxed).clamp(0, CUSHION_MAX_TENTHS) as f64 / 10.0
    }

    /// Sets the adaptive cushion floor and resets the live cushion to it.
    pub fn set_cushion_floor_ms(&self, ms: f64) {
        let tenths = (ms.clamp(MIN_CUSHION_MS, CUSHION_MS) * 10.0).round() as i32;
        self.cushion_min_tenths.store(tenths, Relaxed);
        self.cushion_tenths.store(tenths, Relaxed);
    }

    /// Records a mid-playback underrun and widens the shared cushion by 2 ms (up to 20 ms).
    pub fn on_underrun(&self) {
        self.underruns.fetch_add(1, Relaxed);
        let _ = self.cushion_tenths.try_update(Relaxed, Relaxed, |cur| {
            Some((cur + CUSHION_STEP_TENTHS).min(CUSHION_MAX_TENTHS))
        });
    }

    /// Relaxes the shared cushion by 1 ms down toward its floor.
    pub fn relax_cushion(&self) {
        let floor = self.cushion_min_tenths.load(Relaxed).clamp(0, CUSHION_MAX_TENTHS);
        let _ = self.cushion_tenths.try_update(Relaxed, Relaxed, |cur| {
            (cur > floor).then(|| (cur - CUSHION_RELAX_TENTHS).max(floor))
        });
    }

    /// The delay in effect right now.
    pub fn effective_offset_ms(&self) -> i32 {
        let le = self.offset_le_ms.load(Relaxed);
        if self.le_active.load(Relaxed) && le != Self::NO_LE_OFFSET {
            le
        } else {
            self.offset_ms.load(Relaxed)
        }
    }

    /// Changes the delay in effect: the LE Audio one while LE Audio plays, else
    /// the classic one. The other value is left alone.
    pub fn set_effective_offset_ms(&self, ms: i32) {
        if self.le_active.load(Relaxed) {
            self.offset_le_ms.store(ms, Relaxed);
        } else {
            self.offset_ms.store(ms, Relaxed);
        }
    }

    /// Marks output `idx` (0 = A, 1 = B) as playing or not playing.
    pub fn set_active(&self, idx: usize, active: bool) {
        if idx == 0 {
            self.a_active.store(active, Relaxed);
        } else {
            self.b_active.store(active, Relaxed);
        }
    }

    pub fn is_active(&self, idx: usize) -> bool {
        if idx == 0 {
            self.a_active.load(Relaxed)
        } else {
            self.b_active.load(Relaxed)
        }
    }

    /// Folds the largest absolute sample of a captured buffer into `src_peak`.
    /// Runs on the capture thread.
    pub fn note_source_peak(&self, data: &[f32]) {
        self.src_peak.fetch_max(peak_milli(data), Relaxed);
    }
}

/// Largest absolute sample of `data` in thousandths, limited to 0..=1000
/// (NaN samples count as silence).
pub fn peak_milli(data: &[f32]) -> i32 {
    let peak = data.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    (peak * 1000.0).round().min(1000.0) as i32
}

/// How long output `idx` must hold audio back for a given offset. The offset
/// only means something while both outputs play: if the other output is not
/// active there is nothing to line up with, so this one plays undelayed.
pub fn delay_ms(idx: usize, offset_ms: i32, a_active: bool, b_active: bool) -> f64 {
    let (d, other_active) = if idx == 0 { (offset_ms, b_active) } else { (-offset_ms, a_active) };
    if other_active {
        d.max(0) as f64
    } else {
        0.0
    }
}

/// 5 ms, 1 kHz burst once a second.
pub fn tick_sample(frame: u64, rate: u32) -> f32 {
    let pos = frame % rate as u64;
    if pos < rate as u64 / 200 {
        let t = pos as f32 / rate as f32;
        0.5 * (std::f32::consts::TAU * 1000.0 * t).sin()
    } else {
        0.0
    }
}

pub struct Reader {
    idx: usize,
    src_rate: f64,
    dst_rate: u64,
    ratio: f64,
    channels: usize,
    playing: bool,
    frac: f64,
    cur: [f32; 2],
    next: [f32; 2],
    /// Smoothed queue error in source frames.
    ema: f64,
    /// Current sink gain, glided towards `Ctl::sink_gain` to avoid clicks.
    /// None until the first buffer, which starts at the target without a glide.
    gain: Option<f32>,
    /// Largest gain change per output frame (a full glide takes about 5 ms).
    gain_step: f32,
    /// Output frames played cleanly since the last underrun or relaxation.
    clean_frames: u64,
    /// Last observed `Ctl::underruns` count.
    last_underruns: u32,
    /// Remaining output frames before this reader may report another underrun.
    underrun_cooldown_frames: u64,
}

impl Reader {
    pub fn new(idx: usize, src_rate: u32, dst_rate: u32, channels: usize) -> Self {
        Self {
            idx,
            src_rate: src_rate as f64,
            dst_rate: dst_rate as u64,
            ratio: src_rate as f64 / dst_rate as f64,
            channels,
            playing: false,
            frac: 0.0,
            cur: [0.0; 2],
            next: [0.0; 2],
            ema: 0.0,
            gain: None,
            gain_step: (1.0 / (0.005 * dst_rate as f64)) as f32,
            clean_frames: 0,
            last_underruns: 0,
            underrun_cooldown_frames: 0,
        }
    }

    /// Fills one device buffer. Runs on the device's audio thread.
    pub fn fill(&mut self, out: &mut [f32], queue: &Queue, ctl: &Ctl) {
        let frames = if self.channels == 0 {
            out.fill(0.0);
            return;
        } else {
            out.len() / self.channels
        };
        let delay = delay_ms(
            self.idx,
            ctl.effective_offset_ms(),
            ctl.a_active.load(Relaxed),
            ctl.b_active.load(Relaxed),
        );
        let target = (ctl.cushion_ms() + delay) * self.src_rate / 1000.0;
        let need = frames as f64 * self.ratio;
        let jump = JUMP_MS * self.src_rate / 1000.0;
        let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());

        // Delay was shortened (or we fell far behind): skip ahead.
        let over = q.len() as f64 - (target + need);
        if over > jump {
            let drop_n = (over as usize).min(q.len());
            q.drain(..drop_n);
            self.cur = [0.0; 2];
            self.next = [0.0; 2];
            self.frac = 0.0;
            self.ema = 0.0;
        }
        // Delay was lengthened: hold silence until enough audio has piled up.
        if self.playing && (q.len() as f64) < target + need - jump {
            self.playing = false;
            self.cur = [0.0; 2];
            self.next = [0.0; 2];
            self.frac = 0.0;
        }
        if !self.playing {
            if (q.len() as f64) < target + need {
                out.fill(0.0);
                self.report(ctl, q.len(), 0.0, 0.0);
                return;
            }
            self.playing = true;
            self.cur = [0.0; 2];
            self.next = [0.0; 2];
            self.frac = 0.0;
            self.ema = 0.0;
        }

        let adj = (self.ema / self.src_rate * 0.5).clamp(-MAX_ADJ, MAX_ADJ);
        let step = self.ratio * (1.0 + adj);
        let mono = ctl.mono.load(Relaxed);
        let vol = ctl.vol[self.idx].load(Relaxed) as f32 / 100.0;
        let gain_target = ctl.sink_gain.load(Relaxed) as f32 / 1000.0;
        let mut gain = self.gain.unwrap_or(gain_target);
        let mut peak = 0.0f32;
        let mut starved = false;

        for frame in out.chunks_exact_mut(self.channels) {
            while self.frac >= 1.0 {
                self.cur = self.next;
                match q.pop_front() {
                    Some(f) => self.next = f,
                    None => {
                        if self.playing {
                            starved = true;
                        }
                        self.playing = false;
                        self.next = [0.0; 2];
                    }
                }
                self.frac -= 1.0;
            }
            let t = self.frac as f32;
            let l = self.cur[0] + (self.next[0] - self.cur[0]) * t;
            let r = self.cur[1] + (self.next[1] - self.cur[1]) * t;
            // Mono: both ears get everything. Stereo: A is the right ear, B the left.
            let s = match (mono, self.idx) {
                (true, _) => 0.5 * (l + r),
                (false, 0) => r,
                (false, _) => l,
            };
            gain += (gain_target - gain).clamp(-self.gain_step, self.gain_step);
            let s = (s * vol * gain).clamp(-1.0, 1.0);
            peak = peak.max(s.abs());
            frame.fill(s);
            self.frac += step;
        }

        self.gain = Some(gain);
        let n_frames = frames as u64;
        if self.underrun_cooldown_frames > 0 {
            self.underrun_cooldown_frames = self.underrun_cooldown_frames.saturating_sub(n_frames);
        }
        if starved {
            self.clean_frames = 0;
            if self.underrun_cooldown_frames == 0 {
                ctl.on_underrun();
                self.underrun_cooldown_frames = self.dst_rate / 2;
            }
            self.last_underruns = ctl.underruns.load(Relaxed);
        } else {
            let now_underruns = ctl.underruns.load(Relaxed);
            if now_underruns != self.last_underruns {
                self.last_underruns = now_underruns;
                self.clean_frames = 0;
            } else {
                self.clean_frames = self.clean_frames.saturating_add(n_frames);
                let relax_after = self.dst_rate.saturating_mul(30);
                if relax_after > 0 && self.clean_frames >= relax_after {
                    let designated = self.idx == 0 || !ctl.a_active.load(Relaxed);
                    if designated {
                        ctl.relax_cushion();
                    }
                    self.clean_frames = 0;
                }
            }
        }
        let err = q.len() as f64 - target;
        self.ema += (err - self.ema) * 0.01;
        self.report(ctl, q.len(), adj, peak);
    }

    fn report(&self, ctl: &Ctl, len: usize, adj: f64, peak: f32) {
        ctl.queue_ms[self.idx].store((len as f64 * 1000.0 / self.src_rate) as i32, Relaxed);
        ctl.ppm[self.idx].store((adj * 1e6) as i32, Relaxed);
        ctl.peak[self.idx].fetch_max((peak * 100.0) as i32, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue_with(frames: usize) -> Queue {
        let q: VecDeque<[f32; 2]> = (0..frames).map(|i| [i as f32, -(i as f32)]).collect();
        Arc::new(Mutex::new(q))
    }

    #[test]
    fn source_peak_keeps_the_largest_sample_until_read() {
        let ctl = Ctl::default();
        assert_eq!(ctl.src_peak.swap(0, Relaxed), 0);
        ctl.note_source_peak(&[0.1, -0.5, 0.25]);
        ctl.note_source_peak(&[0.2, 0.3]);
        ctl.note_source_peak(&[]);
        assert_eq!(ctl.src_peak.swap(0, Relaxed), 500, "largest magnitude, sign ignored");
        assert_eq!(ctl.src_peak.load(Relaxed), 0, "reading resets it");
        ctl.note_source_peak(&[3.0, f32::NAN]);
        assert_eq!(ctl.src_peak.swap(0, Relaxed), 1000, "clipped input is limited to 1000");
        assert_eq!(peak_milli(&[f32::NAN]), 0);
    }

    #[test]
    fn the_le_delay_applies_only_while_le_plays_and_is_calibrated() {
        let ctl = Ctl::default();
        ctl.offset_ms.store(180, Relaxed);
        assert_eq!(ctl.effective_offset_ms(), 180);
        ctl.le_active.store(true, Relaxed);
        assert_eq!(ctl.effective_offset_ms(), 180, "not calibrated: the classic value");
        ctl.set_effective_offset_ms(40);
        assert_eq!(ctl.effective_offset_ms(), 40);
        assert_eq!(ctl.offset_ms.load(Relaxed), 180, "classic is untouched");
        ctl.le_active.store(false, Relaxed);
        assert_eq!(ctl.effective_offset_ms(), 180);
        ctl.set_effective_offset_ms(190);
        assert_eq!((ctl.offset_ms.load(Relaxed), ctl.offset_le_ms.load(Relaxed)), (190, 40));
    }

    #[test]
    fn reader_waits_for_the_le_delay_while_le_plays() {
        let ctl = Ctl::default();
        ctl.offset_le_ms.store(100, Relaxed);
        ctl.le_active.store(true, Relaxed);
        let q = queue_with(3000);
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![1.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().all(|s| *s == 0.0), "100 ms are not buffered yet");
        assert_eq!(q.lock().unwrap().len(), 3000);
    }

    #[test]
    fn positive_offset_delays_only_wired() {
        assert_eq!(delay_ms(0, 120, true, true), 120.0);
        assert_eq!(delay_ms(1, 120, true, true), 0.0);
        assert_eq!(delay_ms(0, -30, true, true), 0.0);
        assert_eq!(delay_ms(1, -30, true, true), 30.0);
    }

    #[test]
    fn missing_bluetooth_means_wired_plays_undelayed() {
        assert_eq!(delay_ms(0, 180, true, false), 0.0);
        assert_eq!(delay_ms(0, 180, false, false), 0.0);
        // B coming back restores the configured offset.
        assert_eq!(delay_ms(0, 180, true, true), 180.0);
    }

    #[test]
    fn missing_wired_means_bluetooth_plays_undelayed_even_for_negative_offsets() {
        assert_eq!(delay_ms(1, -50, false, true), 0.0);
        assert_eq!(delay_ms(1, 50, false, true), 0.0);
        assert_eq!(delay_ms(1, -50, true, true), 50.0);
    }

    #[test]
    fn reader_skips_delay_while_b_is_inactive() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed); // the test signal is L = -R, which mono cancels
        ctl.offset_ms.store(100, Relaxed);
        ctl.b_active.store(false, Relaxed);
        // 20 ms cushion + one 10 ms buffer is enough when no delay applies.
        let q = queue_with(48000 * 20 / 1000 + 480 + 10);
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().any(|s| *s != 0.0), "A must play with only the cushion");

        // With B back, the same amount of queued audio is not enough any more.
        ctl.b_active.store(true, Relaxed);
        let q = queue_with(48000 * 20 / 1000 + 480 + 10);
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![1.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().all(|s| *s == 0.0), "A waits for the offset again");
    }

    #[test]
    fn reader_skips_delay_while_a_is_inactive() {
        let ctl = Ctl::default();
        ctl.offset_ms.store(-100, Relaxed);
        ctl.a_active.store(false, Relaxed);
        ctl.mono.store(false, Relaxed);
        let q = queue_with(48000 * 20 / 1000 + 480 + 10);
        let mut r = Reader::new(1, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().any(|s| *s != 0.0), "B must play undelayed when A is missing");
    }

    #[test]
    fn stays_silent_until_delay_is_buffered() {
        let ctl = Ctl::default();
        ctl.offset_ms.store(100, Relaxed);
        // 100 ms delay + 20 ms cushion = 5760 frames at 48 kHz; give it less.
        let q = queue_with(3000);
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![1.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().all(|s| *s == 0.0));
        assert_eq!(q.lock().unwrap().len(), 3000, "nothing may be consumed while waiting");
    }

    #[test]
    fn plays_once_buffered_and_consumes_one_frame_per_output_frame() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed); // the test signal is L = -R, which mono cancels
        let q = queue_with(48000 * 20 / 1000 + 480 + 10);
        let mut r = Reader::new(1, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().any(|s| *s != 0.0));
        let left = q.lock().unwrap().len();
        assert!((left as i64 - 970).abs() <= 2, "left {left}");
    }

    #[test]
    fn stereo_routes_right_to_wired_and_left_to_bluetooth() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed);
        for (idx, sign) in [(0usize, -1.0f32), (1, 1.0)] {
            let q = queue_with(4000);
            let mut r = Reader::new(idx, 48000, 48000, 2);
            let mut out = vec![0.0f32; 200];
            // Values exceed 1.0 and get clamped; only the sign matters here.
            r.fill(&mut out, &q, &ctl);
            let last = *out.last().unwrap();
            assert_eq!(last.signum(), sign, "output {idx}");
        }
    }

    #[test]
    fn resamples_48k_source_to_44k1_device() {
        let ctl = Ctl::default();
        let q = queue_with(48000);
        let mut r = Reader::new(1, 48000, 44100, 2);
        let mut out = vec![0.0f32; 882]; // 441 frames = 10 ms
        r.fill(&mut out, &q, &ctl);
        let used = 48000 - q.lock().unwrap().len();
        // The first call also skips the surplus above the target (jump rule).
        let mut out = vec![0.0f32; 882];
        let before = q.lock().unwrap().len();
        r.fill(&mut out, &q, &ctl);
        let step = before - q.lock().unwrap().len();
        assert!(used > 0);
        assert!((step as i64 - 480).abs() <= 4, "10 ms should use ~480 source frames, used {step}");
    }

    #[test]
    fn muted_sink_gain_glides_to_silence_and_back() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed);
        // Constant 0.5 signal, so output levels read directly as the gain.
        let q: Queue = Arc::new(Mutex::new(VecDeque::new()));
        let top_up = |q: &Queue| {
            let mut q = q.lock().unwrap();
            while q.len() < 2000 {
                q.push_back([0.5f32, 0.5]);
            }
        };
        let mut r = Reader::new(1, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960]; // 480 frames = 10 ms
        top_up(&q);
        r.fill(&mut out, &q, &ctl);
        assert!((out.last().unwrap() - 0.5).abs() < 1e-6, "plays at unity first");

        ctl.sink_gain.store(0, Relaxed);
        top_up(&q);
        r.fill(&mut out, &q, &ctl);
        assert!(out[..8].iter().all(|s| *s > 0.45), "starts the glide near unity, no jump");
        assert!(out[out.len() - 8..].iter().all(|s| *s == 0.0), "silent by the end of the buffer");
        top_up(&q);
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().all(|s| *s == 0.0), "stays silent while muted");

        ctl.sink_gain.store(1000, Relaxed);
        top_up(&q);
        r.fill(&mut out, &q, &ctl);
        assert!(out[..8].iter().all(|s| *s < 0.05), "gain glides up instead of jumping");
        assert!((out.last().unwrap() - 0.5).abs() < 1e-6, "full level after the glide");
    }

    #[test]
    fn sink_gain_muted_from_the_start_is_silent() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed);
        ctl.sink_gain.store(0, Relaxed);
        let q = queue_with(30000);
        let mut r = Reader::new(1, 48000, 48000, 2);
        let mut out = vec![1.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn shortening_delay_skips_ahead() {
        let ctl = Ctl::default();
        let q = queue_with(48000); // a full second queued, target is 20 ms
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(q.lock().unwrap().len() < 48000 * 30 / 1000 + 480);
    }

    #[test]
    fn reader_survives_poisoned_queue_mutex_and_zero_channels() {
        let ctl = Ctl::default();
        let q = queue_with(4000);
        let q2 = q.clone();
        let _ = std::thread::spawn(move || {
            let _g = q2.lock().unwrap();
            panic!("poison queue");
        })
        .join();
        assert!(q.is_poisoned());
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);

        let mut zero = Reader::new(0, 48000, 48000, 0);
        let mut buf = vec![1.0f32; 16];
        zero.fill(&mut buf, &q, &ctl);
        assert!(buf.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn resampler_clears_stale_state_after_silence_gap() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed);
        let q: Queue = Arc::new(Mutex::new(VecDeque::from(vec![[0.9f32, 0.9]; 3000])));
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        // Lengthen delay so Reader drops out of playing state.
        ctl.offset_ms.store(300, Relaxed);
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().all(|s| *s == 0.0));
        // Replace queue with silence and restore 0 ms delay: first resumed sample must be 0, not stale 0.9.
        ctl.offset_ms.store(0, Relaxed);
        *q.lock().unwrap() = VecDeque::from(vec![[0.0f32, 0.0]; 3000]);
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().all(|s| *s == 0.0), "stale sample leaked after silence gap");
    }

    #[test]
    fn recommended_cushion_scales_with_capture_period_and_low_latency() {
        assert_eq!(recommended_cushion_ms(Some(2667), false), CUSHION_MS);
        assert_eq!(recommended_cushion_ms(None, true), CUSHION_MS);
        assert_eq!(recommended_cushion_ms(Some(2667), true), 6.2);
        assert_eq!(recommended_cushion_ms(Some(10000), true), 13.5);
        assert_eq!(recommended_cushion_ms(Some(0), true), MIN_CUSHION_MS);
        assert_eq!(recommended_cushion_ms(Some(25000), true), CUSHION_MS);
    }

    #[test]
    fn low_cushion_plays_with_only_floor_plus_one_buffer() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed);
        ctl.set_cushion_floor_ms(6.0);
        // 6 ms + 10 ms buffer = 768 frames at 48 kHz (far below the 20 ms default).
        let q = queue_with(48000 * 6 / 1000 + 480 + 10);
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(out.iter().any(|s| *s != 0.0), "must play at 6 ms cushion");
    }

    #[test]
    fn mid_playback_underrun_widens_shared_cushion_with_cooldown_and_cap() {
        let ctl = Ctl::default();
        ctl.mono.store(false, Relaxed);
        ctl.set_cushion_floor_ms(6.0);
        assert_eq!(ctl.cushion_tenths.load(Relaxed), 60);

        let mut r0 = Reader::new(0, 48000, 48000, 2);
        let mut r1 = Reader::new(1, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960]; // 480 frames = 10 ms per buffer
        // Start playback with 6 ms cushion + one 10 ms buffer + margin, then drain dry.
        let q = queue_with(48000 * 6 / 1000 + 480 + 10);
        r0.fill(&mut out, &q, &ctl);
        assert_eq!(ctl.underruns.load(Relaxed), 0, "first buffer plays cleanly");
        r0.fill(&mut out, &q, &ctl);
        assert_eq!(ctl.underruns.load(Relaxed), 1, "second buffer runs dry mid-playback");
        assert_eq!(ctl.cushion_tenths.load(Relaxed), 80, "+2.0 ms step");

        // A second underrun inside the 500 ms cooldown does not bump again.
        *q.lock().unwrap() = (0..(48000 * 8 / 1000 + 480 + 10)).map(|i| [i as f32, -(i as f32)]).collect();
        r0.fill(&mut out, &q, &ctl);
        r0.fill(&mut out, &q, &ctl);
        assert_eq!(ctl.underruns.load(Relaxed), 1, "cooldown suppressed duplicate bump");
        assert_eq!(ctl.cushion_tenths.load(Relaxed), 80);

        // Both readers observe the same widened cushion (zero L/R drift).
        let q1 = queue_with(48000 * 7 / 1000 + 480); // enough for 6 ms, NOT enough for 8 ms
        let mut out1 = vec![1.0f32; 960];
        r1.fill(&mut out1, &q1, &ctl);
        assert!(out1.iter().all(|s| *s == 0.0), "other ear also waits for shared 8 ms cushion");

        // Capped at 20.0 ms.
        for _ in 0..20 {
            ctl.on_underrun();
        }
        assert_eq!(ctl.cushion_tenths.load(Relaxed), 200);
    }

    #[test]
    fn clean_playback_relaxes_cushion_down_to_floor() {
        let ctl = Ctl::default();
        ctl.set_cushion_floor_ms(6.0);
        ctl.cushion_tenths.store(80, Relaxed); // 8.0 ms after an earlier underrun

        let mut r = Reader::new(0, 48000, 48000, 2);
        let q = queue_with(48000);
        let mut out = vec![0.0f32; 9600]; // 4800 frames = 100 ms per call
        // 30 s = 300 calls of 100 ms
        for _ in 0..300 {
            if q.lock().unwrap().len() < 10000 {
                let mut guard = q.lock().unwrap();
                guard.extend(std::iter::repeat([0.1f32, 0.1]).take(4800));
            }
            r.fill(&mut out, &q, &ctl);
        }
        assert_eq!(ctl.cushion_tenths.load(Relaxed), 70, "relaxed by -1.0 ms after 30 s");

        for _ in 0..300 {
            if q.lock().unwrap().len() < 10000 {
                let mut guard = q.lock().unwrap();
                guard.extend(std::iter::repeat([0.1f32, 0.1]).take(4800));
            }
            r.fill(&mut out, &q, &ctl);
        }
        assert_eq!(ctl.cushion_tenths.load(Relaxed), 60, "reached floor");

        for _ in 0..300 {
            if q.lock().unwrap().len() < 10000 {
                let mut guard = q.lock().unwrap();
                guard.extend(std::iter::repeat([0.1f32, 0.1]).take(4800));
            }
            r.fill(&mut out, &q, &ctl);
        }
        assert_eq!(ctl.cushion_tenths.load(Relaxed), 60, "does not go below floor");
    }
}
