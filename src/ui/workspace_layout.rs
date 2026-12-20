//! Geometry of the workspace tiling.
//!
//! Separate from `workspace_flow` because it is pure calculation: canvas size
//! and block count go in, a list of slots comes out. It can be tested without
//! any window.

/// Tiles the blocks of the active tab.
///
/// Blocks are born in a cascade, which is good for seeing that another one
/// opened and bad for working with three. The tiling is a nearly square grid:
/// more columns than rows, because the screen is wider than it is tall.
pub(crate) fn tidy(
    canvas_width: f32,
    canvas_height: f32,
    count: usize,
) -> Vec<(f32, f32, f32, f32)> {
    if count == 0 {
        return Vec::new();
    }

    let columns = (count as f32).sqrt().ceil().max(1.0);
    let rows = (count as f32 / columns).ceil().max(1.0);

    const GAP: f32 = 12.0;
    let width = ((canvas_width - GAP * (columns + 1.0)) / columns).max(220.0);
    let height = ((canvas_height - GAP * (rows + 1.0)) / rows).max(140.0);

    (0..count)
        .map(|index| {
            let column = (index as f32) % columns;
            let row = (index as f32 / columns).floor();
            (
                GAP + column * (width + GAP),
                GAP + row * (height + GAP),
                width,
                height,
            )
        })
        .collect()
}
