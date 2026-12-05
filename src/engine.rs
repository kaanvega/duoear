//! Delay, resampling and clock-drift correction for one output device.

use std::collections::VecDeque;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicI32};
use std::sync::{Arc, Mutex};

/// Stereo frames at the sink's sample rate, waiting to be played.
pub type Queue = Arc<Mutex<VecDeque<[f32; 2]>>>;

/// Safety buffer every output keeps, so capture jitter never starves it.
pub const CUSHION_MS: f64 = 20.0;
/// Queue errors above this are fixed by jumping instead of by speed change.
const JUMP_MS: f64 = 40.0;
/// Largest speed change used to follow clock drift (0.5 %: inaudible).
const MAX_ADJ: f64 = 0.005;

/// Live controls and read-outs shared between the UI and the audio threads.
/// Index 0 = output A (wired, right ear), 1 = output B (Bluetooth, left ear).
pub struct Ctl {
    /// Positive: A waits this many ms. Negative: B waits.
    pub offset_ms: AtomicI32,
    pub mono: AtomicBool,
    pub tick: AtomicBool,
    pub vol: [AtomicI32; 2],
    pub queue_ms: [AtomicI32; 2],
    pub ppm: [AtomicI32; 2],
    pub peak: [AtomicI32; 2],
}

impl Default for Ctl {
    fn default() -> Self {
        Self {
            offset_ms: AtomicI32::new(0),
            mono: AtomicBool::new(true),
            tick: AtomicBool::new(false),
            vol: [AtomicI32::new(100), AtomicI32::new(100)],
            queue_ms: Default::default(),
            ppm: Default::default(),
            peak: Default::default(),
        }
    }
}

/// How long output `idx` must hold audio back for a given offset.
pub fn delay_ms(idx: usize, offset_ms: i32) -> f64 {
    let d = if idx == 0 { offset_ms } else { -offset_ms };
    d.max(0) as f64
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
    ratio: f64,
    channels: usize,
    playing: bool,
    frac: f64,
    cur: [f32; 2],
    next: [f32; 2],
    /// Smoothed queue error in source frames.
    ema: f64,
}

impl Reader {
    pub fn new(idx: usize, src_rate: u32, dst_rate: u32, channels: usize) -> Self {
        Self {
            idx,
            src_rate: src_rate as f64,
            ratio: src_rate as f64 / dst_rate as f64,
            channels,
            playing: false,
            frac: 0.0,
            cur: [0.0; 2],
            next: [0.0; 2],
            ema: 0.0,
        }
    }

    /// Fills one device buffer. Runs on the device's audio thread.
    pub fn fill(&mut self, out: &mut [f32], queue: &Queue, ctl: &Ctl) {
        let frames = out.len() / self.channels;
        let delay = delay_ms(self.idx, ctl.offset_ms.load(Relaxed));
        let target = (CUSHION_MS + delay) * self.src_rate / 1000.0;
        let need = frames as f64 * self.ratio;
        let jump = JUMP_MS * self.src_rate / 1000.0;
        let mut q = queue.lock().unwrap();

        // Delay was shortened (or we fell far behind): skip ahead.
        let over = q.len() as f64 - (target + need);
        if over > jump {
            q.drain(..over as usize);
            self.ema = 0.0;
        }
        // Delay was lengthened: hold silence until enough audio has piled up.
        if self.playing && (q.len() as f64) < target + need - jump {
            self.playing = false;
        }
        if !self.playing {
            if (q.len() as f64) < target + need {
                out.fill(0.0);
                self.report(ctl, q.len(), 0.0, 0.0);
                return;
            }
            self.playing = true;
            self.ema = 0.0;
        }

        let adj = (self.ema / self.src_rate * 0.5).clamp(-MAX_ADJ, MAX_ADJ);
        let step = self.ratio * (1.0 + adj);
        let mono = ctl.mono.load(Relaxed);
        let vol = ctl.vol[self.idx].load(Relaxed) as f32 / 100.0;
        let mut peak = 0.0f32;

        for frame in out.chunks_exact_mut(self.channels) {
            while self.frac >= 1.0 {
                self.cur = self.next;
                match q.pop_front() {
                    Some(f) => self.next = f,
                    None => {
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
            let s = (s * vol).clamp(-1.0, 1.0);
            peak = peak.max(s.abs());
            frame.fill(s);
            self.frac += step;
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
    fn positive_offset_delays_only_wired() {
        assert_eq!(delay_ms(0, 120), 120.0);
        assert_eq!(delay_ms(1, 120), 0.0);
        assert_eq!(delay_ms(0, -30), 0.0);
        assert_eq!(delay_ms(1, -30), 30.0);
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
    fn shortening_delay_skips_ahead() {
        let ctl = Ctl::default();
        let q = queue_with(48000); // a full second queued, target is 20 ms
        let mut r = Reader::new(0, 48000, 48000, 2);
        let mut out = vec![0.0f32; 960];
        r.fill(&mut out, &q, &ctl);
        assert!(q.lock().unwrap().len() < 48000 * 30 / 1000 + 480);
    }
}
