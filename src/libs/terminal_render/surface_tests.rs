use super::*;
use crate::libs::terminal_render::{Color, CursorShape, Rgb};

const COLS: usize = 8;
const ROWS: usize = 5;

fn surface() -> Surface {
    Surface::new("none", 15.0)
}

fn theme() -> Theme {
    Theme::dark()
}

fn screen() -> Screen {
    let mut s = Screen::new(COLS, ROWS);
    for (i, cell) in s.cells.iter_mut().enumerate() {
        cell.bg = Color::Rgb(Rgb((i * 7) as u8, 20, 30));
    }
    s
}

fn rows_of(m: Metrics, rgba: &[u8]) -> Vec<Vec<u8>> {
    let stride = COLS * m.cell_w as usize * 4 * m.cell_h as usize;
    rgba.chunks(stride).map(<[u8]>::to_vec).collect()
}

#[test]
fn the_surface_can_leave_the_interface_thread() {
    fn needs_send<T: Send>() {}
    needs_send::<Surface>();
}

#[test]
fn painting_twice_with_the_same_screen_returns_none() {
    let (mut sf, s, t) = (surface(), screen(), theme());
    let m = sf.metrics();
    let frame = sf.paint(&s, &t).expect("first paint draws");
    assert_eq!(frame.width, COLS as u32 * m.cell_w);
    assert_eq!(frame.height, ROWS as u32 * m.cell_h);
    assert!(sf.paint(&s, &t).is_none());
}

#[test]
fn a_one_cell_change_touches_only_that_cells_rows() {
    let (mut sf, mut s, t) = (surface(), screen(), theme());
    let m = sf.metrics();
    let before = rows_of(m, sf.paint(&s, &t).unwrap().rgba);
    s.cell_mut(2, 3).bg = Color::Rgb(Rgb(250, 0, 0));
    let after = rows_of(m, sf.paint(&s, &t).expect("changed").rgba);
    for row in 0..ROWS {
        assert_eq!(before[row] != after[row], row == 2, "row {row}");
    }
}

/// The incremental result must be byte-identical to painting from scratch.
#[test]
fn an_incremental_paint_equals_a_full_one() {
    let (mut inc, mut s, t) = (surface(), screen(), theme());
    inc.paint(&s, &t);
    s.cell_mut(1, 1).bg = Color::Rgb(Rgb(1, 2, 3));
    s.cell_mut(1, 1).underline = crate::libs::terminal_render::Underline::Double;
    s.cell_mut(4, 7).bg = Color::Rgb(Rgb(9, 9, 9));
    s.cursor = Some(Cursor {
        row: 3,
        col: 2,
        shape: CursorShape::Block,
        visible: true,
        focused: true,
    });
    let a = inc.paint(&s, &t).unwrap().rgba.to_vec();
    let b = surface().paint(&s, &t).unwrap().rgba.to_vec();
    assert_eq!(a, b);

    // Moving the cursor away must erase it from the old row.
    s.cursor.as_mut().unwrap().row = 0;
    let a = inc.paint(&s, &t).unwrap().rgba.to_vec();
    let b = surface().paint(&s, &t).unwrap().rgba.to_vec();
    assert_eq!(a, b);
}

#[test]
fn a_theme_change_repaints_everything() {
    let (mut sf, s, mut t) = (surface(), screen(), theme());
    sf.paint(&s, &t);
    t.background = Rgb(1, 1, 1);
    assert!(sf.paint(&s, &t).is_some());
}

#[test]
fn a_font_change_repaints_everything() {
    let (mut sf, s, t) = (surface(), screen(), theme());
    sf.paint(&s, &t);
    sf.set_font("none", 30.0);
    let m = sf.metrics();
    let frame = sf.paint(&s, &t).expect("a new font is a new image");
    assert_eq!(frame.width, COLS as u32 * m.cell_w);
}

#[test]
fn hit_agrees_with_the_painted_cell_origins() {
    let (mut sf, s, t) = (surface(), screen(), theme());
    sf.paint(&s, &t);
    let m = sf.metrics();
    for (col, row) in [(0, 0), (3, 2), (COLS - 1, ROWS - 1), (5, 4)] {
        let (x, y) = (
            (col as u32 * m.cell_w) as f32,
            (row as u32 * m.cell_h) as f32,
        );
        assert_eq!(sf.hit(x, y), (col, row));
        // The last pixel of the cell is still that cell.
        assert_eq!(
            sf.hit(x + m.cell_w as f32 - 0.5, y + m.cell_h as f32 - 0.5),
            (col, row)
        );
    }
    assert_eq!(sf.hit(-5.0, 1e9), (0, ROWS - 1));
}

/// The crash the owner hit: a cursor on a row BELOW the band being repainted
/// made the band's cursor expression run anyway, and `c.row - from`
/// underflowed. It took the whole application down with every open session.
///
/// The guard was correct; `then_some` evaluates its argument eagerly, so the
/// guard never got a chance. Any band that does not contain the cursor
/// reproduces it.
#[test]
fn a_cursor_outside_the_repainted_band_does_not_panic() {
    let (mut sf, mut s, t) = (surface(), screen(), theme());
    s.cursor = Some(Cursor {
        row: ROWS - 1,
        col: 0,
        shape: CursorShape::Block,
        visible: true,
        focused: true,
    });
    sf.paint(&s, &t).expect("the first paint");

    // Change one cell on the FIRST row, so the band repainted is rows 0..2
    // and the cursor on the last row falls outside it.
    s.cell_mut(0, 0).ch = 'x';
    sf.paint(&s, &t).expect("the changed row repaints");

    // And the other way round: a change below a cursor sitting at the top.
    s.cursor = Some(Cursor {
        row: 0,
        col: 0,
        shape: CursorShape::Block,
        visible: true,
        focused: true,
    });
    sf.paint(&s, &t).expect("the cursor moved");
    s.cell_mut(ROWS - 1, 0).ch = 'y';
    sf.paint(&s, &t).expect("the last row repaints");
}

/// A screen whose cells do not cover its own grid: the incremental path
/// slices past the end and panics, which is how a malformed frame looks.
fn broken(s: &Screen) -> Screen {
    let mut b = s.clone();
    b.cells.truncate(3);
    b
}

#[test]
fn a_panic_while_painting_returns_none_instead_of_unwinding() {
    let (mut sf, s, t) = (surface(), screen(), theme());
    sf.paint(&s, &t).expect("first paint");
    assert!(sf.paint(&broken(&s), &t).is_none());
    assert_eq!(sf.take_failure(), Some(Failure::Panicked));
    assert_eq!(sf.take_failure(), None, "reported once");
}

#[test]
fn the_paint_after_a_panic_is_a_full_one() {
    let (mut sf, s, t) = (surface(), screen(), theme());
    let m = sf.metrics();
    let before = rows_of(m, sf.paint(&s, &t).unwrap().rgba);
    assert!(sf.paint(&broken(&s), &t).is_none());
    // Nothing differs from the last good screen, yet it must be redrawn.
    let after = rows_of(m, sf.paint(&s, &t).expect("a full repaint").rgba);
    assert_eq!(before, after);
    assert!(sf.paint(&s, &t).is_none(), "and then incremental again");
}

#[test]
fn repeated_failures_stop_being_retried() {
    let (mut sf, s, t) = (surface(), screen(), theme());
    // Consecutive: no good paint between the failures.
    sf.paint(&s, &t).expect("first paint");
    let b = broken(&s);
    for _ in 0..MAX_FAILURES {
        assert!(!sf.is_halted());
        assert!(sf.paint(&b, &t).is_none());
    }
    assert!(sf.is_halted());
    assert_eq!(sf.take_failure(), Some(Failure::Halted));
    assert!(
        sf.paint(&s, &t).is_none(),
        "a good screen is not tried either"
    );
}

/// Run by hand: `cargo test --release construction_cost -- --ignored --nocapture`.
/// What opening a block and one zoom step cost the thread that does it.
#[test]
#[ignore]
fn construction_cost() {
    use std::time::Instant;
    for blocks in [1usize, 4, 8] {
        let t = Instant::now();
        let mut surfaces: Vec<Surface> = (0..blocks)
            .map(|_| Surface::new("Consolas", 26.0))
            .collect();
        let open = t.elapsed();
        let t = Instant::now();
        for s in &mut surfaces {
            s.set_font("Consolas", 28.0);
        }
        let zoom = t.elapsed();

        // The same work as the flow now does it: workers build, the calling
        // thread only spawns and later moves the result in.
        let t = Instant::now();
        let handles: Vec<_> = (0..blocks)
            .map(|_| std::thread::spawn(|| Surface::new("Consolas", 30.0)))
            .collect();
        let spawn = t.elapsed();
        let t = Instant::now();
        let _built: Vec<Surface> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let wall = t.elapsed();
        println!(
            "{blocks} blocks: open {open:?} (on the caller), zoom step {zoom:?} (on the caller); \
             off-thread: caller spawns in {spawn:?}, all ready after {wall:?} more"
        );
    }
}
