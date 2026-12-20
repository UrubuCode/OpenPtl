//! The pixel buffer and the few operations on it: spans, and one blend.

use super::fonts::Mask;
use super::types::Rgb;

/// RGBA8, row-major, always opaque.
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u8>,
}

impl Canvas {
    /// Reuses `data`'s allocation and fills it with `bg`.
    pub fn new(mut data: Vec<u8>, w: u32, h: u32, bg: Rgb) -> Self {
        data.clear();
        data.reserve(w as usize * h as usize * 4);
        for _ in 0..w as usize * h as usize {
            data.extend_from_slice(&[bg.0, bg.1, bg.2, 255]);
        }
        Canvas {
            w: w as i32,
            h: h as i32,
            data,
        }
    }

    /// Fills `[x0, x1) x [y0, y1)`, clipped to the buffer.
    pub fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Rgb) {
        let (x0, x1) = (x0.max(0), x1.min(self.w));
        let (y0, y1) = (y0.max(0), y1.min(self.h));
        if x0 >= x1 {
            return;
        }
        for y in y0..y1 {
            let start = (y * self.w + x0) as usize * 4;
            let end = (y * self.w + x1) as usize * 4;
            for i in (start..end).step_by(4) {
                self.data[i] = c.0;
                self.data[i + 1] = c.1;
                self.data[i + 2] = c.2;
            }
        }
    }

    /// As `fill`, blended at `alpha` (0..=255).
    pub fn fill_alpha(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: Rgb, alpha: u8) {
        if alpha == 255 {
            return self.fill(x0, y0, x1, y1, c);
        }
        for y in y0.max(0)..y1.min(self.h) {
            for x in x0.max(0)..x1.min(self.w) {
                self.blend(x, y, c, alpha);
            }
        }
    }

    /// Blends one pixel; the caller has already clipped.
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: Rgb, alpha: u8) {
        if alpha == 0 {
            return;
        }
        let i = (y * self.w + x) as usize * 4;
        let a = alpha as u32;
        let mix = |dst: u8, src: u8| ((dst as u32 * (255 - a) + src as u32 * a + 127) / 255) as u8;
        let px = &mut self.data[i..i + 3];
        px[0] = mix(px[0], c.0);
        px[1] = mix(px[1], c.1);
        px[2] = mix(px[2], c.2);
    }

    /// Blends a glyph mask whose origin lands on `(ox, oy)`. `curve` is the
    /// 256-entry coverage row for this foreground.
    pub fn blend_mask(&mut self, mask: &Mask, ox: i32, oy: i32, fg: Rgb, curve: &[u8]) {
        let (mw, mh) = (mask.w as i32, mask.h as i32);
        let x_from = (-ox).max(0);
        let x_to = mw.min(self.w - ox);
        for row in 0..mh {
            let y = oy + row;
            if y < 0 || y >= self.h {
                continue;
            }
            for col in x_from..x_to {
                let x = ox + col;
                if mask.color {
                    let s = (row * mw + col) as usize * 4;
                    let px = &mask.data[s..s + 4];
                    self.blend(x, y, Rgb(px[0], px[1], px[2]), px[3]);
                } else {
                    let cov = mask.data[(row * mw + col) as usize];
                    self.blend(x, y, fg, curve[cov as usize]);
                }
            }
        }
    }
}
