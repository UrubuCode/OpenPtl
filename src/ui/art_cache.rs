//! The shapes of box drawing, block and Braille characters, ready for Slint.
//!
//! A full-screen `btop` is thousands of such cells and only a couple of
//! hundred distinct characters, so each shape is built once and handed out as
//! a clone of the same model. Slint's models are not `Send`, hence a
//! thread-local: the grid is only ever converted on the event loop.

use std::cell::RefCell;
use std::collections::HashMap;

use slint::{ModelRc, VecModel};

use super::ArtRect;
use crate::libs::terminal_art;

thread_local! {
    static SHAPES: RefCell<HashMap<char, (ModelRc<ArtRect>, i32)>> = RefCell::new(HashMap::new());
}

/// The rectangles and the rounded-corner code for a character. Empty and zero
/// when the font should draw it.
pub(super) fn shape_of(c: char) -> (ModelRc<ArtRect>, i32) {
    SHAPES.with(|cache| {
        cache
            .borrow_mut()
            .entry(c)
            .or_insert_with(|| build(c))
            .clone()
    })
}

fn build(c: char) -> (ModelRc<ArtRect>, i32) {
    let Some(shape) = terminal_art::shape(c) else {
        return (ModelRc::default(), 0);
    };
    let rects: Vec<ArtRect> = shape
        .rects
        .iter()
        .map(|rect| ArtRect {
            x0: rect.x0,
            ox0: rect.ox0,
            y0: rect.y0,
            oy0: rect.oy0,
            x1: rect.x1,
            ox1: rect.ox1,
            y1: rect.y1,
            oy1: rect.oy1,
            alpha: rect.alpha,
        })
        .collect();
    (ModelRc::new(VecModel::from(rects)), shape.round)
}
