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

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG 2.x relative luminance.
    fn wcag(c: Rgb) -> f64 {
        let f = |v: u8| {
            let s = v as f64 / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
    }

    fn ratio(a: Rgb, b: Rgb) -> f64 {
        let (x, y) = (wcag(a), wcag(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// The floor for text. Every entry of the light palette reaches it.
    const TEXT: f64 = 4.5;

    fn cell(fg: Color, bg: Color, attrs: Attrs) -> Cell {
        Cell {
            fg,
            bg,
            attrs,
            ..Cell::default()
        }
    }

    #[test]
    fn every_light_entry_is_legible_on_the_light_background() {
        let t = Theme::light();
        for (i, c) in t.palette.iter().enumerate() {
            let r = ratio(*c, t.background);
            assert!(r >= TEXT, "light ANSI {i} is {r:.2}:1 on the background");
        }
        assert!(ratio(t.foreground, t.background) >= 7.0);
    }

    #[test]
    fn the_two_edge_entries_are_legible_in_their_own_theme() {
        // Bright black on light paper and bright white on dark.
        let (d, l) = (Theme::dark(), Theme::light());
        assert!(ratio(l.palette[8], l.background) >= TEXT);
        assert!(ratio(l.palette[15], l.background) >= TEXT);
        assert!(ratio(d.palette[8], d.background) >= 3.0);
        assert!(ratio(d.palette[15], d.background) >= TEXT);
    }

    #[test]
    fn default_colours_resolve_to_the_theme_in_both_themes() {
        for t in [Theme::dark(), Theme::light()] {
            let plain = resolve(&t, &Cell::default(), false);
            assert_eq!((plain.fg, plain.bg), (t.foreground, t.background));
            let cursor = resolve(&t, &Cell::default(), true);
            assert_eq!((cursor.fg, cursor.bg), (t.cursor_text, t.cursor));
            assert!(
                ratio(t.cursor, t.background) >= 7.0,
                "cursor must stand out"
            );
            let inverse = resolve(
                &t,
                &cell(Color::Default, Color::Default, Attrs::INVERSE),
                false,
            );
            assert_eq!((inverse.fg, inverse.bg), (t.background, t.foreground));
            assert!(ratio(inverse.fg, inverse.bg) >= 7.0);
        }
    }

    #[test]
    fn selection_and_search_stay_readable_on_the_light_theme() {
        let t = Theme::light();
        for mark in [Marks::SELECTED, Marks::SEARCH_HIT, Marks::SEARCH_CURRENT] {
            let mut c = cell(Color::Default, Color::Default, Attrs::default());
            c.marks = mark;
            let r = resolve(&t, &c, false);
            assert!(ratio(r.fg, r.bg) >= TEXT, "mark {mark:?}");
        }
    }
}
