//! Box drawing, blocks, shades, quadrants and Braille, painted as geometry.
//!
//! The table of shapes is `terminal_art`'s: it says which rectangles a
//! character is made of, in sixteenths of the cell plus half strokes. Here
//! they become filled spans in a pixel buffer. Every edge is rounded to a whole
//! pixel from the cell origin, and the arms of a line run to `0` and to the
//! cell size exactly, so a line continues across a cell boundary with no seam:
//! the cell is a whole number of pixels and the glyph never moves.

use crate::libs::terminal_art::{ArtRect, Shape};

use super::canvas::Canvas;
use super::types::{Metrics, Rgb};

fn edge(frac: i32, off: i32, side: u32, stroke: u32) -> i32 {
    (frac as f32 * side as f32 / 16.0 + off as f32 * stroke as f32 / 2.0).round() as i32
}

/// Paints `shape` in the cell whose top-left pixel is `(x, y)`.
pub fn paint(c: &mut Canvas, shape: &Shape, x: i32, y: i32, m: &Metrics, fg: Rgb) {
    let stroke = m.thickness;
    for r in &shape.rects {
        paint_rect(c, r, x, y, m, stroke, fg);
    }
    if shape.round > 0 {
        paint_round(c, shape.round, x, y, m, stroke, fg);
    }
}

fn paint_rect(c: &mut Canvas, r: &ArtRect, x: i32, y: i32, m: &Metrics, stroke: u32, fg: Rgb) {
    let x0 = x + edge(r.x0, r.ox0, m.cell_w, stroke);
    let x1 = x + edge(r.x1, r.ox1, m.cell_w, stroke);
    let y0 = y + edge(r.y0, r.oy0, m.cell_h, stroke);
    let y1 = y + edge(r.y1, r.oy1, m.cell_h, stroke);
    let alpha = (r.alpha.clamp(0, 100) * 255 + 50) / 100;
    c.fill_alpha(x0, y0, x1, y1, fg, alpha as u8);
}

/// `╭ ╮ ╰ ╯`: two straight arms and a quarter arc between them, the arc
/// anti-aliased from its distance to the radius.
fn paint_round(c: &mut Canvas, which: i32, x: i32, y: i32, m: &Metrics, stroke: u32, fg: Rgb) {
    let (sx, sy) = match which {
        1 => (1.0, 1.0),
        2 => (-1.0, 1.0),
        3 => (1.0, -1.0),
        _ => (-1.0, -1.0),
    };
    let s = stroke as f32;
    let (cx, cy) = (m.cell_w as f32 / 2.0, m.cell_h as f32 / 2.0);
    let r = cx.min(cy);
    let (ax, ay) = (cx + sx * r, cy + sy * r);

    // Straight arms from the arc's ends to the cell edge.
    let (h0, h1) = if sx > 0.0 {
        (ax.round() as i32, m.cell_w as i32)
    } else {
        (0, ax.round() as i32)
    };
    let (v0, v1) = if sy > 0.0 {
        (ay.round() as i32, m.cell_h as i32)
    } else {
        (0, ay.round() as i32)
    };
    let (ty0, ty1) = ((cy - s / 2.0).round() as i32, (cy + s / 2.0).round() as i32);
    let (tx0, tx1) = ((cx - s / 2.0).round() as i32, (cx + s / 2.0).round() as i32);
    c.fill(x + h0, y + ty0, x + h1, y + ty1, fg);
    c.fill(x + tx0, y + v0, x + tx1, y + v1, fg);

    for py in 0..m.cell_h as i32 {
        for px in 0..m.cell_w as i32 {
            let (fx, fy) = (px as f32 + 0.5, py as f32 + 0.5);
            // Only the quadrant that faces the cell centre carries the arc.
            if (fx - ax) * sx > 0.0 || (fy - ay) * sy > 0.0 {
                continue;
            }
            let d = ((fx - ax).powi(2) + (fy - ay).powi(2)).sqrt();
            let cov = (s / 2.0 + 0.5 - (d - r).abs()).clamp(0.0, 1.0);
            let (gx, gy) = (x + px, y + py);
            if cov > 0.0 && gx >= 0 && gy >= 0 && gx < c.w && gy < c.h {
                c.blend(gx, gy, fg, (cov * 255.0).round() as u8);
            }
        }
    }
}
