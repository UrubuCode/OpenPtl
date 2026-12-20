//! Turning a cell's stated colours into the two pixels that will be painted.

use super::coverage::luminance;
use super::types::{Attrs, Cell, Color, Marks, Rgb, Theme};

/// The pair a cell is drawn with, after inverse, marks, dim and the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Resolved {
    pub fg: Rgb,
    pub bg: Rgb,
}

/// An entry of the 256-colour table.
pub fn indexed(theme: &Theme, i: u8) -> Rgb {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match i {
        0..=15 => theme.palette[i as usize],
        16..=231 => {
            let n = (i - 16) as usize;
            Rgb(CUBE[n / 36], CUBE[(n / 6) % 6], CUBE[n % 6])
        }
        _ => {
            let v = 8 + 10 * (i - 232);
            Rgb(v, v, v)
        }
    }
}

fn color(theme: &Theme, c: Color, default: Rgb) -> Rgb {
    match c {
        Color::Default => default,
        Color::Indexed(i) => indexed(theme, i),
        Color::Rgb(rgb) => rgb,
    }
}

/// The colour an underline is drawn in.
pub fn underline_color(theme: &Theme, cell: &Cell, fg: Rgb) -> Rgb {
    match cell.underline_color {
        Some(c) => color(theme, c, fg),
        None => fg,
    }
}

fn dim(fg: Rgb, bg: Rgb, factor: f32) -> Rgb {
    let mix = |f: u8, b: u8| (b as f32 + (f as f32 - b as f32) * factor).round() as u8;
    Rgb(mix(fg.0, bg.0), mix(fg.1, bg.1), mix(fg.2, bg.2))
}

/// Order matters and is fixed: inverse swaps the pair first, then the marks
/// paint over it, then dim, and a block cursor overrides everything.
pub fn resolve(theme: &Theme, cell: &Cell, block_cursor: bool) -> Resolved {
    let fg_color = match (cell.fg, theme.bold_is_bright, cell.attrs.has(Attrs::BOLD)) {
        (Color::Indexed(i), true, true) if i < 8 => Color::Indexed(i + 8),
        (c, _, _) => c,
    };
    let mut fg = color(theme, fg_color, theme.foreground);
    let mut bg = color(theme, cell.bg, theme.background);
    if cell.attrs.has(Attrs::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    if cell.marks.has(Marks::SEARCH_CURRENT) {
        (fg, bg) = (theme.search_fg, theme.search_current_bg);
    } else if cell.marks.has(Marks::SEARCH_HIT) {
        (fg, bg) = (theme.search_fg, theme.search_bg);
    }
    if cell.marks.has(Marks::SELECTED) {
        bg = theme.selection_bg;
        fg = theme.selection_fg.unwrap_or(fg);
    }
    if cell.attrs.has(Attrs::DIM) {
        fg = dim(fg, bg, theme.dim_factor);
    }
    if block_cursor {
        (fg, bg) = (theme.cursor_text, theme.cursor);
    }
    Resolved { fg, bg }
}

pub fn lum(c: Rgb) -> f32 {
    luminance(c.0, c.1, c.2)
}
