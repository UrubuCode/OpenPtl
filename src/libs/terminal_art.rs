//! Box drawing, block, shade, quadrant and Braille characters, as shapes.
//!
//! A glyph drawn at a fractional advance never joins its neighbour: the line
//! of `│` or `─` stops a hair short, or overshoots, and a frame (`btop`,
//! `htop`, `mc`) comes out broken. These characters are therefore painted as
//! pixel-snapped rectangles that run to the very edge of the cell, so a line
//! continues across the boundary exactly.
//!
//! The approach (a table of four arm weights per box character, rectangles
//! snapped to whole pixels, rounded corners as quarter arcs, shades as fills
//! at a fixed alpha) follows `ternaryshell` by ilhamnadhif, MIT licensed —
//! https://github.com/ilhamnadhif/ternaryshell, `src/ui/terminal.rs`
//! (`box_lines`, `draw_special`). The table of arm weights is derived from it;
//! the geometry here is our own, expressed as data so the interface only has
//! to evaluate it.
//!
//! The character stays in the grid: the cell keeps its column and copying
//! still yields the real text. This module only says what to paint.
//!
//! ## Coordinates
//!
//! Each rectangle edge is `frac / 16` of the cell side plus `off` half
//! stroke-widths, measured from the cell origin. The interface evaluates
//! `round(frac * side / 16 + off * stroke / 2)`, which is why a stroke
//! centred on the cell stays whole-pixel for odd and even cells alike.

/// One rectangle of a shape. `x0`..`y1` are sixteenths of the cell; the `o*`
/// fields are offsets in half strokes. `alpha` is a percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtRect {
    pub x0: i32,
    pub ox0: i32,
    pub y0: i32,
    pub oy0: i32,
    pub x1: i32,
    pub ox1: i32,
    pub y1: i32,
    pub oy1: i32,
    pub alpha: i32,
}

/// What to paint for one character.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shape {
    pub rects: Vec<ArtRect>,
    /// 0 none, 1 `╭`, 2 `╮`, 3 `╰`, 4 `╯`: a stroked quarter arc.
    pub round: i32,
}

/// Does this character have a shape? Cheap: it builds nothing.
#[cfg(test)]
pub fn is_art(c: char) -> bool {
    arms(c).is_some()
        || rounded(c) > 0
        || matches!(c, '\u{2580}'..='\u{259F}')
        || matches!(c, '\u{2801}'..='\u{28FF}')
}

/// The shape of a character, or `None` when the font should draw it.
pub fn shape(c: char) -> Option<Shape> {
    if let Some(arms) = arms(c) {
        return Some(Shape {
            rects: box_rects(arms),
            round: 0,
        });
    }
    let round = rounded(c);
    if round > 0 {
        return Some(Shape {
            rects: Vec::new(),
            round,
        });
    }
    let rects = match c {
        '\u{2580}'..='\u{259F}' => block_rects(c)?,
        '\u{2801}'..='\u{28FF}' => braille_rects(c as u32 - 0x2800),
        _ => return None,
    };
    Some(Shape { rects, round: 0 })
}

fn rounded(c: char) -> i32 {
    match c {
        '╭' => 1,
        '╮' => 2,
        '╰' => 3,
        '╯' => 4,
        _ => 0,
    }
}

fn fill(x0: i32, y0: i32, x1: i32, y1: i32, alpha: i32) -> ArtRect {
    ArtRect {
        x0,
        ox0: 0,
        y0,
        oy0: 0,
        x1,
        ox1: 0,
        y1,
        oy1: 0,
        alpha,
    }
}

fn block_rects(c: char) -> Option<Vec<ArtRect>> {
    let code = c as u32;
    Some(match c {
        '\u{2580}' => vec![fill(0, 0, 16, 8, 100)],
        // Lower one eighth up to seven eighths.
        '\u{2581}'..='\u{2587}' => {
            let n = (code - 0x2580) as i32 * 2;
            vec![fill(0, 16 - n, 16, 16, 100)]
        }
        '\u{2588}' => vec![fill(0, 0, 16, 16, 100)],
        // Left seven eighths down to one eighth.
        '\u{2589}'..='\u{258F}' => {
            let n = (8 - (code - 0x2588) as i32) * 2;
            vec![fill(0, 0, n, 16, 100)]
        }
        '\u{2590}' => vec![fill(8, 0, 16, 16, 100)],
        '\u{2591}' => vec![fill(0, 0, 16, 16, 25)],
        '\u{2592}' => vec![fill(0, 0, 16, 16, 50)],
        '\u{2593}' => vec![fill(0, 0, 16, 16, 75)],
        '\u{2594}' => vec![fill(0, 0, 16, 2, 100)],
        '\u{2595}' => vec![fill(14, 0, 16, 16, 100)],
        '\u{2596}'..='\u{259F}' => {
            // Quadrant masks: upper-left, upper-right, lower-left, lower-right.
            let (ul, ur, ll, lr) = match c {
                '\u{2596}' => (0, 0, 1, 0),
                '\u{2597}' => (0, 0, 0, 1),
                '\u{2598}' => (1, 0, 0, 0),
                '\u{2599}' => (1, 0, 1, 1),
                '\u{259A}' => (1, 0, 0, 1),
                '\u{259B}' => (1, 1, 1, 0),
                '\u{259C}' => (1, 1, 0, 1),
                '\u{259D}' => (0, 1, 0, 0),
                '\u{259E}' => (0, 1, 1, 0),
                _ => (0, 1, 1, 1),
            };
            let mut out = Vec::new();
            for (on, x, y) in [(ul, 0, 0), (ur, 8, 0), (ll, 0, 8), (lr, 8, 8)] {
                if on == 1 {
                    out.push(fill(x, y, x + 8, y + 8, 100));
                }
            }
            out
        }
        _ => return None,
    })
}

/// Braille dots as small rectangles. Bit order is the Unicode one: dots 1-3
/// down the left column, 4-6 down the right, then 7 and 8 on the bottom row.
fn braille_rects(mask: u32) -> Vec<ArtRect> {
    const DOTS: [(i32, i32); 8] = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (0, 3),
        (1, 3),
    ];
    DOTS.iter()
        .enumerate()
        .filter(|(bit, _)| mask & (1 << bit) != 0)
        .map(|(_, &(col, row))| {
            let x = if col == 0 { 2 } else { 10 };
            let y = row * 4 + 1;
            fill(x, y, x + 4, y + 2, 100)
        })
        .collect()
}

/// Arm weights `[up, right, down, left]`: 0 none, 1 light, 2 heavy, 3 double.
fn arms(c: char) -> Option<[u8; 4]> {
    Some(match c {
        '─' => [0, 1, 0, 1],
        '━' => [0, 2, 0, 2],
        '│' => [1, 0, 1, 0],
        '┃' => [2, 0, 2, 0],
        '┌' => [0, 1, 1, 0],
        '┍' => [0, 2, 1, 0],
        '┎' => [0, 1, 2, 0],
        '┏' => [0, 2, 2, 0],
        '┐' => [0, 0, 1, 1],
        '┑' => [0, 0, 1, 2],
        '┒' => [0, 0, 2, 1],
        '┓' => [0, 0, 2, 2],
        '└' => [1, 1, 0, 0],
        '┕' => [1, 2, 0, 0],
        '┖' => [2, 1, 0, 0],
        '┗' => [2, 2, 0, 0],
        '┘' => [1, 0, 0, 1],
        '┙' => [1, 0, 0, 2],
        '┚' => [2, 0, 0, 1],
        '┛' => [2, 0, 0, 2],
        '├' => [1, 1, 1, 0],
        '┤' => [1, 0, 1, 1],
        '┬' => [0, 1, 1, 1],
        '┴' => [1, 1, 0, 1],
        '┼' => [1, 1, 1, 1],
        '┣' => [2, 2, 2, 0],
        '┫' => [2, 0, 2, 2],
        '┳' => [0, 2, 2, 2],
        '┻' => [2, 2, 0, 2],
        '╋' => [2, 2, 2, 2],
        '═' => [0, 3, 0, 3],
        '║' => [3, 0, 3, 0],
        '╔' => [0, 3, 3, 0],
        '╗' => [0, 0, 3, 3],
        '╚' => [3, 3, 0, 0],
        '╝' => [3, 0, 0, 3],
        '╠' => [3, 3, 3, 0],
        '╣' => [3, 0, 3, 3],
        '╦' => [0, 3, 3, 3],
        '╩' => [3, 3, 0, 3],
        '╬' => [3, 3, 3, 3],
        '╒' => [0, 3, 1, 0],
        '╓' => [0, 1, 3, 0],
        '╕' => [0, 0, 1, 3],
        '╖' => [0, 0, 3, 1],
        '╘' => [1, 3, 0, 0],
        '╙' => [3, 1, 0, 0],
        '╛' => [1, 0, 0, 3],
        '╜' => [3, 0, 0, 1],
        '╞' => [1, 3, 1, 0],
        '╟' => [3, 1, 3, 0],
        '╡' => [1, 0, 1, 3],
        '╢' => [3, 0, 3, 1],
        '╤' => [0, 3, 1, 3],
        '╥' => [0, 1, 3, 1],
        '╧' => [1, 3, 0, 3],
        '╨' => [3, 1, 0, 1],
        '╪' => [1, 3, 1, 3],
        '╫' => [3, 1, 3, 1],
        '╴' => [0, 0, 0, 1],
        '╵' => [1, 0, 0, 0],
        '╶' => [0, 1, 0, 0],
        '╷' => [0, 0, 1, 0],
        '╸' => [0, 0, 0, 2],
        '╹' => [2, 0, 0, 0],
        '╺' => [0, 2, 0, 0],
        '╻' => [0, 0, 2, 0],
        '╼' => [0, 2, 0, 1],
        '╽' => [1, 0, 2, 0],
        '╾' => [0, 1, 0, 2],
        '╿' => [2, 0, 1, 0],
        _ => return None,
    })
}

/// The strokes an arm of this weight is made of, as lateral intervals in half
/// strokes around the centre: one for light and heavy, two for double.
fn strokes(weight: u8) -> &'static [(i32, i32)] {
    match weight {
        1 => &[(-1, 1)],
        2 => &[(-2, 2)],
        _ => &[(-3, -1), (1, 3)],
    }
}

/// How far past the centre an arm's stroke reaches, in half strokes; negative
/// means it stops short of it.
///
/// `lo` and `hi` are the weights of the two perpendicular arms, on the low and
/// high side of the stroke; `opposite` is the arm straight across. The rules
/// are what make doubles read right: the inner stroke of a double corner stops
/// at the other inner stroke, the outer one runs on to the far side, and a
/// single line meeting a double one starts at the nearest stroke.
fn inward(weight: u8, side: i32, lo: u8, hi: u8, opposite: u8) -> i32 {
    if weight == 3 {
        let (near, far) = if side < 0 { (lo, hi) } else { (hi, lo) };
        return if near == 3 {
            -1
        } else if opposite > 0 {
            0
        } else if near.max(far) > 0 {
            near.max(far) as i32
        } else {
            1
        };
    }
    if opposite > 0 {
        0
    } else if lo > 0 && hi > 0 && lo.max(hi) == 3 {
        -1
    } else if lo.max(hi) > 0 {
        lo.max(hi) as i32
    } else {
        weight as i32
    }
}

fn box_rects(arms: [u8; 4]) -> Vec<ArtRect> {
    let mut out = Vec::new();
    for dir in 0..4usize {
        let weight = arms[dir];
        if weight == 0 {
            continue;
        }
        let opposite = arms[(dir + 2) % 4];
        // Perpendicular neighbours: for a vertical arm left then right, for a
        // horizontal one up then down.
        let (lo, hi) = if dir % 2 == 0 {
            (arms[3], arms[1])
        } else {
            (arms[0], arms[2])
        };
        for &(a, b) in strokes(weight) {
            let side = if a < 0 && b <= 0 { -1 } else { 1 };
            let reach = inward(weight, side, lo, hi, opposite);
            // The two halves of an unbroken line are one rectangle.
            let through = opposite == weight && reach == 0;
            if through && dir >= 2 {
                continue;
            }
            let rect = match dir {
                0 => edges(
                    (8, a),
                    (0, 0),
                    (8, b),
                    if through { (16, 0) } else { (8, reach) },
                ),
                1 => edges(
                    if through { (0, 0) } else { (8, -reach) },
                    (8, a),
                    (16, 0),
                    (8, b),
                ),
                2 => edges((8, a), (8, -reach), (8, b), (16, 0)),
                _ => edges((0, 0), (8, a), (8, reach), (8, b)),
            };
            out.push(rect);
        }
    }
    out
}

/// A rectangle from its corners, each a `(sixteenths, half strokes)` pair.
fn edges(x0: (i32, i32), y0: (i32, i32), x1: (i32, i32), y1: (i32, i32)) -> ArtRect {
    ArtRect {
        x0: x0.0,
        ox0: x0.1,
        y0: y0.0,
        oy0: y0.1,
        x1: x1.0,
        ox1: x1.1,
        y1: y1.0,
        oy1: y1.1,
        alpha: 100,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_line_is_one_rectangle() {
        for c in ['─', '│', '━', '┃'] {
            assert_eq!(shape(c).unwrap().rects.len(), 1, "{c}");
        }
    }

    #[test]
    fn a_horizontal_line_runs_edge_to_edge() {
        let rect = shape('─').unwrap().rects[0];
        assert_eq!((rect.x0, rect.ox0, rect.x1, rect.ox1), (0, 0, 16, 0));
    }

    #[test]
    fn plain_text_has_no_shape() {
        assert!(shape('a').is_none());
        assert!(!is_art('a'));
        assert!(!is_art('\u{2800}'), "an empty Braille cell is blank");
    }

    #[test]
    fn braille_has_one_rectangle_per_dot() {
        assert_eq!(shape('\u{28FF}').unwrap().rects.len(), 8);
        assert_eq!(shape('\u{2801}').unwrap().rects.len(), 1);
    }

    #[test]
    fn every_claimed_character_has_a_shape() {
        for code in 0x2500..=0x259F_u32 {
            let c = char::from_u32(code).unwrap();
            assert_eq!(is_art(c), shape(c).is_some(), "{c} U+{code:04X}");
        }
    }

    #[test]
    fn shades_carry_their_alpha() {
        assert_eq!(shape('░').unwrap().rects[0].alpha, 25);
        assert_eq!(shape('▓').unwrap().rects[0].alpha, 75);
    }
}
