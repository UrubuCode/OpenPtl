//! Testes da geometria dos blocos: cascata, foco e limites do canvas.

use super::*;

fn block(x: f32, y: f32, width: f32, height: f32) -> Block {
    Block {
        id: "b".into(),
        kind: BlockKind::Terminal,
        title: String::new(),
        subtitle: String::new(),
        session: String::new(),
        x,
        y,
        width,
        height,
        minimized: false,
    }
}

#[test]
fn a_block_cannot_leave_through_the_right_or_the_bottom() {
    let mut moved = block(900.0, 700.0, 400.0, 300.0);
    contain(&mut moved, (1000.0, 800.0));

    assert_eq!(moved.x, 600.0);
    assert_eq!(moved.y, 500.0);
}

#[test]
fn a_block_cannot_leave_through_the_left_or_the_top() {
    let mut moved = block(-50.0, -30.0, 400.0, 300.0);
    contain(&mut moved, (1000.0, 800.0));

    assert_eq!(moved.x, 0.0);
    assert_eq!(moved.y, 0.0);
}

#[test]
fn a_block_larger_than_the_canvas_shrinks_to_fit() {
    let mut oversized = block(0.0, 0.0, 2000.0, 1500.0);
    contain(&mut oversized, (1000.0, 800.0));

    assert_eq!(oversized.width, 1000.0);
    assert_eq!(oversized.height, 800.0);
    assert_eq!(oversized.x, 0.0);
}

#[test]
fn the_minimum_size_wins_over_a_tiny_canvas() {
    let mut squeezed = block(0.0, 0.0, 400.0, 300.0);
    contain(&mut squeezed, (100.0, 90.0));

    assert_eq!(squeezed.width, MIN_WIDTH);
    assert_eq!(squeezed.height, MIN_HEIGHT);
}

#[test]
fn an_unmeasured_canvas_leaves_the_block_alone() {
    let mut untouched = block(900.0, 700.0, 400.0, 300.0);
    contain(&mut untouched, (0.0, 0.0));

    assert_eq!(untouched.x, 900.0);
    assert_eq!(untouched.y, 700.0);
}
