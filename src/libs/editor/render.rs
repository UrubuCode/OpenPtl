//! Painting the editor into pixels.

use cosmic_text::{Color, Edit};

use super::highlight::Palette;
use super::TextEditor;

impl TextEditor {
    /// Draws into an RGBA buffer of exactly [`Self::size`] pixels, in place.
    ///
    /// The buffer is the caller's, normally the one Slint will show, so a frame
    /// is allocated once and never copied. The pixels are straight RGBA over an
    /// opaque background, so the question of premultiplying does not arise.
    pub fn render_into(&mut self, palette: Palette, pixels: &mut [u8]) {
        let (width, height) = (self.width as usize, self.height as usize);
        if width == 0 || height == 0 || pixels.len() < width * height * 4 {
            return;
        }
        self.refresh_style();

        let background = palette.background;
        for pixel in pixels[..width * height * 4].as_chunks_mut::<4>().0 {
            pixel[0] = background.r();
            pixel[1] = background.g();
            pixel[2] = background.b();
            pixel[3] = 255;
        }

        let shared = self.shared.clone();
        let mut shared = shared.borrow_mut();
        let shared = &mut *shared;
        self.live().draw(
            &mut shared.fonts,
            &mut shared.cache,
            palette.text,
            palette.cursor,
            palette.selection,
            palette.selected_text,
            |x, y, w, h, color| {
                blend(pixels, width, height, x, y, w, h, color);
            },
        );
    }

    /// Redoes the highlighting if the text or the theme changed since the last
    /// time. Not on a movement, a click or a selection: those leave the colours
    /// exactly as they were.
    ///
    /// Whole and not incremental: the parser state of a line depends on the
    /// previous ones — opening a block comment recolours the rest of the file —
    /// and a wrong incremental highlighting is worse than none.
    fn refresh_style(&mut self) {
        if !self.needs_restyle {
            return;
        }
        self.needs_restyle = false;

        let shared = self.shared.clone();
        let mut shared = shared.borrow_mut();
        let shared = &mut *shared;
        let (path, dark) = (&self.path, self.dark);
        self.ed.with_buffer_mut(|buffer| {
            shared
                .highlighter
                .apply(path, dark, buffer, &mut shared.fonts);
        });
    }
}

/// Blends a colour rectangle into the buffer.
///
/// `cosmic-text` hands over the glyph already antialiased in the alpha, so the blending
/// has to be done here: writing the colour directly would leave the edge of the letters
/// jagged.
#[allow(clippy::too_many_arguments)]
fn blend(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    color: Color,
) {
    let alpha = color.a() as u32;
    if alpha == 0 {
        return;
    }

    for row in 0..h as i32 {
        let py = y + row;
        if py < 0 || py as usize >= height {
            continue;
        }

        for column in 0..w as i32 {
            let px = x + column;
            if px < 0 || px as usize >= width {
                continue;
            }

            let offset = (py as usize * width + px as usize) * 4;
            let target = &mut pixels[offset..offset + 4];
            target[0] = mix(target[0], color.r(), alpha);
            target[1] = mix(target[1], color.g(), alpha);
            target[2] = mix(target[2], color.b(), alpha);
            target[3] = 255;
        }
    }
}

fn mix(under: u8, over: u8, alpha: u32) -> u8 {
    ((over as u32 * alpha + under as u32 * (255 - alpha)) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::mix;

    /// Blends over an opaque background: zero alpha writes nothing, full alpha replaces.
    #[test]
    fn a_glyph_edge_blends_instead_of_replacing() {
        assert_eq!(mix(0, 255, 0), 0);
        assert_eq!(mix(0, 255, 255), 255);
        assert_eq!(mix(0, 255, 128), 128);
        assert_eq!(mix(100, 200, 0), 100);
    }
}
