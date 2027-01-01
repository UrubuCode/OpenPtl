//! What every open file shares: fonts, glyph cache and grammars.
//!
//! The font database is the machine's whole font set and the grammars are
//! hundreds of regexes; building them per file made opening slow and ten files
//! ten times heavier. They live once per thread (the interface thread) and
//! each document borrows them for the length of one operation.

use std::cell::RefCell;
use std::rc::Rc;

use cosmic_text::{FontSystem, SwashCache};

use super::highlight::Highlighter;

pub struct Shared {
    pub fonts: FontSystem,
    pub cache: SwashCache,
    pub highlighter: Highlighter,
}

/// A handle onto the thread's one set of resources.
pub type Handle = Rc<RefCell<Shared>>;

thread_local! {
    static SHARED: Handle = Rc::new(RefCell::new(Shared {
        fonts: crate::libs::terminal_fonts::system(),
        cache: SwashCache::new(),
        highlighter: Highlighter::new(),
    }));
}

/// The resources of this thread, created on first use.
pub fn handle() -> Handle {
    SHARED.with(Rc::clone)
}
