//! Underlines and strike, as spans.

use super::canvas::Canvas;
use super::types::{Metrics, Rgb, Underline};

/// Draws an underline across `[x, x + width)` of the cell row at `y`.
///
/// The patterns run on the absolute x, not on the cell's, so a curly line is
/// one wave across neighbouring cells and a dashed one does not restart.
pub fn underline(
    c: &mut Canvas,
    kind: Underline,
    x: i32,
    y: i32,
    width: i32,
    m: &Metrics,
    col: Rgb,
) {
    let t = m.thickness as i32;
    let top = y + m.underline_y as i32;
    let bottom_limit = y + m.cell_h as i32;
    match kind {
        Underline::None => {}
        Underline::Single => c.fill(x, top, x + width, top + t, col),
        Underline::Double => {
            // Pull the first line up when the second would fall out of the cell.
            let first = top.min(bottom_limit - 3 * t).max(y);
            c.fill(x, first, x + width, first + t, col);
            c.fill(x, first + 2 * t, x + width, first + 3 * t, col);
        }
        Underline::Curly => {
            let amp = t.max(1);
            let top = top.min(bottom_limit - (2 * amp + t)).max(y);
            let period = (m.cell_w as i32).max(4);
            for px in x..x + width {
                // Triangle wave 0..=2*amp, phase tied to the absolute column.
                let pos = (px.rem_euclid(period)) as f32 / period as f32;
                let tri = if pos < 0.5 {
                    pos * 2.0
                } else {
                    2.0 - pos * 2.0
                };
                let dy = (tri * (2 * amp) as f32).round() as i32;
                c.fill(px, top + dy, px + 1, top + dy + t, col);
            }
        }
        Underline::Dotted => {
            let top = top.min(bottom_limit - t).max(y);
            for px in x..x + width {
                if (px / t.max(1)) % 2 == 0 {
                    c.fill(px, top, px + 1, top + t, col);
                }
            }
        }
        Underline::Dashed => {
            let top = top.min(bottom_limit - t).max(y);
            let (on, period) = (3 * t, 5 * t);
            for px in x..x + width {
                if px.rem_euclid(period) < on {
                    c.fill(px, top, px + 1, top + t, col);
                }
            }
        }
    }
}

pub fn strike(c: &mut Canvas, x: i32, y: i32, width: i32, m: &Metrics, col: Rgb) {
    let top = y + m.strike_y as i32;
    c.fill(x, top, x + width, top + m.thickness as i32, col);
}
