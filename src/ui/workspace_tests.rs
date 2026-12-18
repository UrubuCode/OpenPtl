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
        restore: None,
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

mod tidy_tests {
    #![allow(unused_imports)]
    use crate::ui::workspace_layout::tidy;

    #[test]
    fn nothing_to_tidy_is_not_an_error() {
        assert!(tidy(1000.0, 800.0, 0).is_empty());
    }

    /// Um bloco sozinho ocupa o canvas, menos a folga.
    #[test]
    fn a_single_block_fills_the_canvas() {
        let slots = tidy(1000.0, 800.0, 1);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].0, 12.0);
        assert_eq!(slots[0].1, 12.0);
        assert_eq!(slots[0].2, 976.0);
    }

    /// Nenhum bloco se sobrepoe: arrumar que deixa dois em cima do outro nao
    /// arrumou nada.
    #[test]
    fn tidied_blocks_never_overlap() {
        for count in 1..=9 {
            let slots = tidy(1400.0, 900.0, count);
            assert_eq!(slots.len(), count);
            for (i, a) in slots.iter().enumerate() {
                for b in slots.iter().skip(i + 1) {
                    let apart_x = a.0 + a.2 <= b.0 + 0.01 || b.0 + b.2 <= a.0 + 0.01;
                    let apart_y = a.1 + a.3 <= b.1 + 0.01 || b.1 + b.3 <= a.1 + 0.01;
                    assert!(apart_x || apart_y, "blocos {} e outro se sobrepoem", i);
                }
            }
        }
    }

    /// Canvas minusculo nao gera bloco de tamanho negativo nem invisivel.
    #[test]
    fn a_tiny_canvas_still_yields_usable_blocks() {
        for (x, y, w, h) in tidy(200.0, 100.0, 6) {
            assert!(w >= 220.0 && h >= 140.0);
            assert!(x >= 0.0 && y >= 0.0);
        }
    }
}
