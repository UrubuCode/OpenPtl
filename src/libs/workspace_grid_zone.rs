//! Which part of a cell a pointer is over: its middle, or one of its edges.
//!
//! Dropping a block on the middle swaps the two cells; dropping near an edge
//! splits the cell and puts the block in the half on that side. Pure geometry,
//! kept apart from the grid so the band can be tuned and tested alone.

use super::workspace_grid::{Edge, Rect};

/// Widest an edge band gets, in pixels. On a big cell a quarter of it would
/// leave a middle too small to aim at.
pub(crate) const MAX_BAND: i32 = 96;

/// The band is a quarter of the cell's side, capped at [`MAX_BAND`]: a cell at
/// the 200 px minimum has 50 px on each side and a 100 px middle, so a swap is
/// always possible; a wide cell has a band a pointer can hit without aiming.
fn band(side: i32) -> f32 {
    (side as f32 / 4.0).min(MAX_BAND as f32)
}

/// `None` is the middle (swap). In a corner, the edge the pointer is deeper
/// into wins, measured in bands so a tall cell does not favour the sides.
pub(crate) fn edge_at(rect: Rect, x: f32, y: f32) -> Option<Edge> {
    let (bx, by) = (band(rect.width), band(rect.height));
    let left = x - rect.x as f32;
    let right = (rect.x + rect.width) as f32 - x;
    let top = y - rect.y as f32;
    let bottom = (rect.y + rect.height) as f32 - y;
    let depths = [
        (Edge::Left, left / bx),
        (Edge::Right, right / bx),
        (Edge::Top, top / by),
        (Edge::Bottom, bottom / by),
    ];
    depths
        .into_iter()
        .filter(|(_, depth)| *depth < 1.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(edge, _)| edge)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: Rect = Rect {
        x: 100,
        y: 50,
        width: 400,
        height: 300,
    };

    #[test]
    fn the_middle_is_a_swap() {
        assert_eq!(edge_at(CELL, 300.0, 200.0), None);
    }

    #[test]
    fn each_side_is_found() {
        assert_eq!(edge_at(CELL, 110.0, 200.0), Some(Edge::Left));
        assert_eq!(edge_at(CELL, 490.0, 200.0), Some(Edge::Right));
        assert_eq!(edge_at(CELL, 300.0, 55.0), Some(Edge::Top));
        assert_eq!(edge_at(CELL, 300.0, 345.0), Some(Edge::Bottom));
    }

    #[test]
    fn a_corner_goes_to_the_edge_it_is_deeper_into() {
        // 10 px from the left, 40 px from the top: left is deeper.
        assert_eq!(edge_at(CELL, 110.0, 90.0), Some(Edge::Left));
        assert_eq!(edge_at(CELL, 140.0, 60.0), Some(Edge::Top));
    }

    #[test]
    fn a_minimum_cell_keeps_a_middle() {
        let small = Rect {
            x: 0,
            y: 0,
            width: 200,
            height: 120,
        };
        assert_eq!(edge_at(small, 100.0, 60.0), None);
    }

    #[test]
    fn the_band_stops_growing_on_a_huge_cell() {
        let huge = Rect {
            x: 0,
            y: 0,
            width: 2000,
            height: 1000,
        };
        assert_eq!(edge_at(huge, 90.0, 500.0), Some(Edge::Left));
        assert_eq!(edge_at(huge, 110.0, 500.0), None);
    }
}
