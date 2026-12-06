//! The tray and window icon, drawn in code: two filled circles side by side
//! (one per ear). Accent colour when DuoEar is on, grey when it is off.

/// Accent colour (on) and grey (off), as RGB.
const ACCENT: [u8; 3] = [38, 132, 255];
const GREY: [u8; 3] = [140, 140, 140];

/// RGBA pixels (row-major, `size` x `size`) of the icon. Edges are
/// anti-aliased with 4x4 supersampling.
pub fn rgba(size: u32, enabled: bool) -> Vec<u8> {
    let rgb = if enabled { ACCENT } else { GREY };
    let s = size as f32;
    // Two circles of radius 0.2 * size with a small gap, centred vertically.
    let radius = 0.2 * s;
    let centres = [(0.27 * s, 0.5 * s), (0.73 * s, 0.5 * s)];
    const SUB: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut inside = 0;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let px = x as f32 + (sx as f32 + 0.5) / SUB as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SUB as f32;
                    if centres.iter().any(|&(cx, cy)| (px - cx).powi(2) + (py - cy).powi(2) <= radius * radius) {
                        inside += 1;
                    }
                }
            }
            let alpha = (inside * 255 / (SUB * SUB)) as u8;
            out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], alpha]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(buf: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * size + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    #[test]
    fn icon_has_the_right_size_and_two_circles() {
        let buf = rgba(32, true);
        assert_eq!(buf.len(), 32 * 32 * 4);
        // Centres of both circles are opaque accent, the gap between them and the corners are clear.
        assert_eq!(pixel(&buf, 32, 9, 16), [38, 132, 255, 255]);
        assert_eq!(pixel(&buf, 32, 23, 16), [38, 132, 255, 255]);
        assert_eq!(pixel(&buf, 32, 16, 16)[3], 0);
        assert_eq!(pixel(&buf, 32, 0, 0)[3], 0);
    }

    #[test]
    fn disabled_icon_is_grey() {
        let buf = rgba(32, false);
        assert_eq!(pixel(&buf, 32, 9, 16), [140, 140, 140, 255]);
    }
}
