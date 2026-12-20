use super::*;

const CW: u32 = 9;
const CH: u32 = 18;
const RED: Rgb = Rgb(200, 0, 0);
const GREEN: Rgb = Rgb(0, 200, 0);
const WHITE: Rgb = Rgb(255, 255, 255);

fn metrics() -> Metrics {
    Metrics::new(CW, CH, 14, 15.0)
}

/// A renderer that needs no font: art, backgrounds and decorations only.
fn bare() -> Renderer {
    Renderer::new(Fonts::new("none", 15.0))
}

/// A renderer with a real monospaced face, or `None` on a machine without one.
fn with_font() -> Option<(Renderer, Metrics)> {
    let mut fonts = Fonts::new(crate::libs::terminal_fonts::default_family(), 18.0);
    if !fonts.has_family() {
        let any = fonts.any_monospaced()?;
        fonts = Fonts::new(&any, 18.0);
    }
    let m = fonts.metrics();
    Some((Renderer::new(fonts), m))
}

fn px(buf: &[u8], width: u32, x: u32, y: u32) -> Rgb {
    let i = ((y * width + x) * 4) as usize;
    Rgb(buf[i], buf[i + 1], buf[i + 2])
}

fn crop(buf: &[u8], width: u32, x0: u32, y0: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for y in y0..y0 + h {
        let s = ((y * width + x0) * 4) as usize;
        out.extend_from_slice(&buf[s..s + (w * 4) as usize]);
    }
    out
}

fn theme() -> Theme {
    let mut t = Theme::dark();
    t.background = Rgb(0, 0, 0);
    t
}

#[test]
fn the_renderer_can_leave_the_interface_thread() {
    fn send<T: Send>() {}
    send::<Renderer>();
    send::<Screen>();
}

#[test]
fn output_is_opaque_rgba_of_the_exact_size() {
    let m = metrics();
    let buf = bare().render(&Screen::new(5, 3), &theme(), &m);
    assert_eq!(buf.len(), (5 * CW * 3 * CH * 4) as usize);
    assert!(buf.chunks(4).all(|p| p[3] == 255));
}

#[test]
fn a_background_run_covers_exactly_its_columns() {
    let m = metrics();
    let mut screen = Screen::new(6, 2);
    for col in 2..5 {
        screen.cell_mut(1, col).bg = Color::Rgb(RED);
    }
    let w = 6 * CW;
    let buf = bare().render(&screen, &theme(), &m);
    for y in 0..2 * CH {
        for x in 0..w {
            let inside = y >= CH && (2 * CW..5 * CW).contains(&x);
            let want = if inside { RED } else { Rgb(0, 0, 0) };
            assert_eq!(px(&buf, w, x, y), want, "pixel {x},{y}");
        }
    }
}

#[test]
fn inverse_swaps_the_pair_and_hidden_keeps_only_the_background() {
    let m = metrics();
    let mut screen = Screen::new(2, 1);
    let a = screen.cell_mut(0, 0);
    (a.fg, a.bg, a.attrs) = (Color::Rgb(GREEN), Color::Rgb(RED), Attrs::INVERSE);
    let b = screen.cell_mut(0, 1);
    (b.ch, b.fg, b.bg, b.attrs) = ('#', Color::Rgb(GREEN), Color::Rgb(RED), Attrs::HIDDEN);
    let buf = bare().render(&screen, &theme(), &m);
    let w = 2 * CW;
    assert_eq!(px(&buf, w, 0, 0), GREEN);
    for y in 0..CH {
        for x in CW..2 * CW {
            assert_eq!(px(&buf, w, x, y), RED);
        }
    }
}

#[test]
fn marks_paint_the_background_and_dim_pulls_the_foreground_in() {
    let mut screen = Screen::new(2, 1);
    screen.cell_mut(0, 0).marks = Marks::SELECTED;
    screen.cell_mut(0, 1).marks = Marks::SEARCH_CURRENT;
    let t = theme();
    let buf = bare().render(&screen, &t, &metrics());
    assert_eq!(px(&buf, 2 * CW, 0, 0), t.selection_bg);
    assert_eq!(px(&buf, 2 * CW, CW, 0), t.search_current_bg);

    let cell = Cell {
        fg: Color::Rgb(WHITE),
        attrs: Attrs::DIM,
        ..Cell::default()
    };
    let r = palette::resolve(&t, &cell, false);
    assert!(r.fg.0 < 255 && r.fg.0 > 100);
}

#[test]
fn a_curly_underline_stays_in_its_rows_and_moves_between_them() {
    let m = metrics();
    let mut screen = Screen::new(4, 1);
    for col in 0..4 {
        let c = screen.cell_mut(0, col);
        c.underline = Underline::Curly;
        c.underline_color = Some(Color::Rgb(RED));
    }
    let w = 4 * CW;
    let buf = bare().render(&screen, &theme(), &m);
    let mut rows = std::collections::BTreeSet::new();
    for y in 0..CH {
        for x in 0..w {
            if px(&buf, w, x, y) == RED {
                rows.insert(y);
            }
        }
    }
    let first = *rows.first().unwrap();
    let last = *rows.last().unwrap();
    assert!(last < CH, "stays inside the cell");
    assert!(
        last > first + m.thickness - 1,
        "the wave spans more than a stroke"
    );
    // The wave is continuous across the cell boundary: column CW-1 and CW both inked.
    let inked = |x| (0..CH).any(|y| px(&buf, w, x, y) == RED);
    assert!(inked(CW - 1) && inked(CW));
}

#[test]
fn the_other_underlines_use_their_own_patterns() {
    let m = metrics();
    let draw = |kind| {
        let mut screen = Screen::new(3, 1);
        for col in 0..3 {
            let c = screen.cell_mut(0, col);
            c.underline = kind;
            c.underline_color = Some(Color::Rgb(RED));
        }
        let buf = bare().render(&screen, &theme(), &m);
        buf.chunks(4).filter(|p| p[0] == 200).count()
    };
    let single = draw(Underline::Single);
    assert!(draw(Underline::Double) >= single * 2 - 3);
    assert!(draw(Underline::Dotted) < single);
    assert!(draw(Underline::Dashed) < single && draw(Underline::Dashed) > draw(Underline::Dotted));
}

#[test]
fn light_box_arms_meet_exactly_at_the_cell_boundary() {
    let m = metrics();
    let mut screen = Screen::new(3, 3);
    screen.put_str(0, 0, "┌─┐");
    screen.put_str(1, 0, "│");
    screen.put_str(2, 0, "│");
    let mut t = theme();
    t.foreground = WHITE;
    let w = 3 * CW;
    let buf = bare().render(&screen, &t, &m);
    let ink = |x, y| px(&buf, w, x, y) == WHITE;

    // The horizontal line: the same rows are inked on both sides of each seam.
    let rows: Vec<u32> = (0..CH).filter(|&y| ink(CW + 1, y)).collect();
    assert_eq!(rows.len(), m.thickness as usize);
    for seam in [CW, 2 * CW] {
        for &y in &rows {
            assert!(ink(seam - 1, y) && ink(seam, y), "seam at x={seam}, y={y}");
        }
    }

    // The vertical line, down the seam between rows 1 and 2, and from the corner.
    let cols: Vec<u32> = (0..CW).filter(|&x| ink(x, CH + 2)).collect();
    assert_eq!(cols.len(), m.thickness as usize);
    for &x in &cols {
        assert!(
            ink(x, 2 * CH - 1) && ink(x, 2 * CH),
            "vertical seam at x={x}"
        );
        assert!(
            ink(x, CH - 1) && ink(x, CH),
            "corner meets the line below it"
        );
    }
}

#[test]
fn a_shade_is_the_foreground_at_its_alpha() {
    let m = metrics();
    let mut screen = Screen::new(1, 1);
    screen.put_str(0, 0, "▒");
    let mut t = theme();
    t.foreground = WHITE;
    let buf = bare().render(&screen, &t, &m);
    let p = px(&buf, CW, 3, 3);
    assert!((p.0 as i32 - 128).abs() <= 2);
}

#[test]
fn a_glyph_lands_on_its_cell_origin_and_the_advance_is_forced() {
    let Some((mut r, m)) = with_font() else {
        eprintln!("no monospaced font on this machine; skipped");
        return;
    };
    let mut screen = Screen::new(6, 1);
    screen.put_str(0, 0, "H");
    screen.put_str(0, 4, "H");
    let w = 6 * m.cell_w;
    let buf = r.render(&screen, &theme(), &m);
    let cell = |c| crop(&buf, w, c * m.cell_w, 0, m.cell_w, m.cell_h);
    assert_ne!(cell(0), cell(1), "something was drawn");
    assert_eq!(cell(0), cell(4), "same glyph, same pixels, at any column");
    assert!(cell(1) == cell(2), "blank cells stay blank");
    // No ink leaks into the neighbours of a lone letter.
    let mut lone = Screen::new(3, 1);
    lone.put_str(0, 1, "H");
    let buf = r.render(&lone, &theme(), &m);
    let w = 3 * m.cell_w;
    assert!(crop(&buf, w, 0, 0, m.cell_w, m.cell_h)
        .iter()
        .all(|&b| b == 0 || b == 255));
    let blank = Screen::new(3, 1);
    let empty = r.render(&blank, &theme(), &m);
    assert_eq!(
        crop(&buf, w, 0, 0, m.cell_w, m.cell_h),
        crop(&empty, w, 0, 0, m.cell_w, m.cell_h)
    );
}

#[test]
fn a_block_cursor_over_a_glyph_leaves_it_readable() {
    let Some((mut r, m)) = with_font() else {
        eprintln!("no monospaced font on this machine; skipped");
        return;
    };
    let mut screen = Screen::new(2, 1);
    screen.put_str(0, 0, "W");
    screen.cursor = Some(Cursor {
        row: 0,
        col: 0,
        shape: CursorShape::Block,
        visible: true,
        focused: true,
    });
    let t = theme();
    let buf = r.render(&screen, &t, &m);
    let cell = crop(&buf, 2 * m.cell_w, 0, 0, m.cell_w, m.cell_h);
    let count = |c: Rgb| {
        cell.chunks(4)
            .filter(|p| p[0] == c.0 && p[1] == c.1 && p[2] == c.2)
            .count()
    };
    assert!(count(t.cursor) > 0, "the block is there");
    assert!(count(t.cursor_text) > 0, "and the letter stands out of it");
    assert!(count(t.cursor) > count(t.cursor_text) / 2);
}

/// Share of inked pixels that are nearly solid: the measure behind "light
/// text loses ink". A pixel is inked when it moved at least 5% of the way from
/// the background to the foreground and solid when it moved at least 70%.
fn solid_share(buf: &[u8], fg: Rgb, bg: Rgb) -> f32 {
    let (mut inked, mut solid) = (0u32, 0u32);
    let span = (fg.0 as f32 - bg.0 as f32).abs().max(1.0);
    for p in buf.chunks(4) {
        let t = (p[0] as f32 - bg.0 as f32).abs() / span;
        if t >= 0.05 {
            inked += 1;
        }
        if t >= 0.70 {
            solid += 1;
        }
    }
    solid as f32 / inked.max(1) as f32
}

#[test]
fn the_coverage_curve_raises_the_solid_ink_share_of_light_text() {
    let Some((mut r, m)) = with_font() else {
        eprintln!("no monospaced font on this machine; skipped");
        return;
    };
    let mut screen = Screen::new(24, 1);
    screen.put_str(0, 0, "Terminal rendering. ");
    let mut t = theme();
    t.foreground = Rgb(230, 230, 230);

    t.coverage = CoverageParams::OFF;
    let raw = solid_share(&r.render(&screen, &t, &m), t.foreground, t.background);
    t.coverage = CoverageParams::default();
    let corrected = solid_share(&r.render(&screen, &t, &m), t.foreground, t.background);
    eprintln!("solid-ink share: raw {raw:.3}, corrected {corrected:.3}");

    assert!(raw > 0.0 && raw < 1.0);
    assert!(corrected > raw + 0.08, "{raw:.3} -> {corrected:.3}");
    assert!(
        corrected < 0.9,
        "the correction must not turn text into blocks"
    );
}

#[test]
fn the_same_input_gives_the_same_bytes() {
    let Some((mut r, m)) = with_font() else {
        eprintln!("no monospaced font on this machine; skipped");
        return;
    };
    let mut screen = Screen::new(10, 2);
    screen.put_str(0, 0, "determinism ┌─┐");
    screen.cell_mut(0, 1).attrs = Attrs::BOLD.with(Attrs::ITALIC);
    screen.cell_mut(0, 2).underline = Underline::Curly;
    let t = Theme::dark();
    let first = r.render(&screen, &t, &m);
    let (family, size) = (r.fonts_mut().family().to_owned(), r.fonts_mut().size());
    let mut again = Renderer::new(Fonts::new(&family, size));
    assert_eq!(first, again.render(&screen, &t, &m));
    assert_eq!(first, r.render(&screen, &t, &m));
}

/// The font's own full block and an accented capital stay inside the cell, at
/// the sizes where the baseline used to sit 1-2 px too high.
#[test]
fn the_full_block_and_row_zero_accents_fit_the_cell() {
    for size in [13.0_f32, 14.0, 15.0, 16.25, 19.5, 26.0] {
        let mut fonts = Fonts::new(crate::libs::terminal_fonts::default_family(), size);
        if !fonts.has_family() {
            return;
        }
        let m = fonts.metrics();
        for c in ['\u{2588}', 'À', 'Å', 'Ǻ'] {
            let g = fonts.glyph(c, false, false).expect("glyph");
            let (top, bottom) = (
                m.baseline as i32 - g.top,
                m.baseline as i32 - g.top + g.h as i32,
            );
            eprintln!(
                "size {size} {c:?}: cell_h {} baseline {} glyph rows {top}..{bottom}",
                m.cell_h, m.baseline
            );
            if c == '\u{2588}' {
                assert!(top >= 0 && bottom <= m.cell_h as i32, "█ at {size} px");
            }
        }
    }
}
