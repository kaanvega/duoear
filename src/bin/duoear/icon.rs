//! The tray and window icon, drawn in code: one mark per ear, blue for the left
//! and orange for the right. While sound plays the marks stretch with it, an
//! ear whose device is gone becomes an amber ring, and both are grey when
//! DuoEar is off.

const LEFT: [u8; 3] = [45, 140, 255];
const RIGHT: [u8; 3] = [255, 122, 42];
const AMBER: [u8; 3] = [255, 176, 32];
const GREY: [u8; 3] = [140, 140, 140];

/// Highest [`Face::level`].
pub const LEVELS: u8 = 7;

/// Everything the icon shows. Equal faces give equal pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Face {
    pub on: bool,
    /// The ear's device is gone or in error: left, right.
    pub lost: [bool; 2],
    /// Loudness, 0 (two dots) to [`LEVELS`] (two tall pills).
    pub level: u8,
}

impl Face {
    pub fn still(on: bool) -> Self {
        Self { on, lost: [false; 2], level: 0 }
    }
}

/// Distance from a point to the vertical pill around `(cx, cy)`; `half` is the
/// half length of its straight part. A half of 0 is a circle.
fn pill(px: f32, py: f32, cx: f32, cy: f32, half: f32, radius: f32) -> f32 {
    let dy = ((py - cy).abs() - half).max(0.0);
    ((px - cx).powi(2) + dy * dy).sqrt() - radius
}

/// RGBA pixels (row-major, `size` x `size`) of the icon. Edges are
/// anti-aliased with 4x4 supersampling.
pub fn rgba(size: u32, face: Face) -> Vec<u8> {
    let s = size as f32;
    let radius = 0.19 * s;
    let half = 0.25 * s * f32::from(face.level.min(LEVELS)) / f32::from(LEVELS);
    const SUB: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // The marks do not overlap, so the pixel's half decides which one counts.
            let ear = usize::from(x * 2 >= size);
            let cx = if ear == 0 { 0.26 * s } else { 0.74 * s };
            let lost = face.on && face.lost[ear];
            let mut inside = 0;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let px = x as f32 + (sx as f32 + 0.5) / SUB as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SUB as f32;
                    let hit = if !face.on {
                        pill(px, py, cx, 0.5 * s, 0.0, radius) <= 0.0
                    } else if lost {
                        // A ring: still there, but hollow.
                        (-0.09 * s..=0.0).contains(&pill(px, py, cx, 0.5 * s, 0.0, radius + 0.02 * s))
                    } else {
                        pill(px, py, cx, 0.5 * s, half, radius) <= 0.0
                    };
                    inside += u32::from(hit);
                }
            }
            let rgb = match (face.on, lost, ear) {
                (false, ..) => GREY,
                (_, true, _) => AMBER,
                (_, _, 0) => LEFT,
                _ => RIGHT,
            };
            out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], (inside * 255 / (SUB * SUB)) as u8]);
        }
    }
    out
}

/// Turns raw source levels into icon levels. It ranges itself to the loudest
/// recent sound (like the display), rises at once and falls gently.
#[derive(Debug, Default)]
pub struct Meter {
    loudest: f32,
    value: f32,
}

impl Meter {
    /// `level` is the source peak (0..=1), `dt` the seconds since the last call.
    pub fn push(&mut self, level: f32, dt: f32) -> u8 {
        let dt = dt.clamp(0.0, 1.0);
        self.loudest = (self.loudest * (-dt / 3.0).exp()).max(level).max(0.02);
        let now = (level / self.loudest).clamp(0.0, 1.0).powf(1.4);
        self.value = now.max(self.value * (-dt / 0.16).exp());
        (self.value * f32::from(LEVELS)).round() as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(buf: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * 32 + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    #[test]
    fn a_still_icon_is_two_dots_in_the_ear_colours() {
        let buf = rgba(32, Face::still(true));
        assert_eq!(buf.len(), 32 * 32 * 4);
        assert_eq!(pixel(&buf, 8, 16), [45, 140, 255, 255]);
        assert_eq!(pixel(&buf, 23, 16), [255, 122, 42, 255]);
        for (x, y) in [(16, 16), (0, 0), (8, 6), (23, 26)] {
            assert_eq!(pixel(&buf, x, y)[3], 0, "{x},{y}");
        }
    }

    #[test]
    fn sound_stretches_both_marks() {
        let buf = rgba(32, Face { level: LEVELS, ..Face::still(true) });
        assert_eq!((pixel(&buf, 8, 6)[3], pixel(&buf, 23, 26)[3]), (255, 255));
        assert_eq!((pixel(&buf, 8, 0)[3], pixel(&buf, 16, 16)[3]), (0, 0), "it stays inside the icon");
    }

    #[test]
    fn a_lost_ear_is_an_amber_ring_and_the_other_keeps_playing() {
        let buf = rgba(32, Face { on: true, lost: [true, false], level: LEVELS });
        assert_eq!(pixel(&buf, 8, 16)[3], 0, "hollow");
        assert_eq!(pixel(&buf, 3, 16)[..3], [255, 176, 32]);
        assert!(pixel(&buf, 3, 16)[3] > 128);
        assert_eq!(pixel(&buf, 23, 26), [255, 122, 42, 255]);
    }

    #[test]
    fn an_icon_that_is_off_is_grey_and_still() {
        let buf = rgba(32, Face { on: false, lost: [true, true], level: LEVELS });
        assert_eq!(buf, rgba(32, Face::still(false)));
        assert_eq!(pixel(&buf, 8, 16), [140, 140, 140, 255]);
    }

    #[test]
    fn the_meter_rises_at_once_falls_gently_and_finds_its_own_range() {
        let mut m = Meter::default();
        assert_eq!(m.push(0.0, 0.066), 0);
        assert_eq!(m.push(0.1, 0.066), LEVELS, "quiet music fills the range too");
        let after = m.push(0.0, 0.066);
        assert!(after > 0 && after < LEVELS, "{after}");
        for _ in 0..20 {
            m.push(0.0, 0.066);
        }
        assert_eq!(m.push(0.0, 0.066), 0);
        assert_eq!(m.push(0.0001, 0.066), 0, "noise is not sound");
    }
}
