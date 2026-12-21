//! The terminal's colours, kept in one place.
//!
//! Split from `terminal_surface_flow` to keep that file under the 500-line
//! limit, and because this is the seam where the interface theme meets the
//! rasteriser's palette.

use crate::libs::terminal_render::{Rgb, Theme};

/// The terminal's background and text, as the interface theme defines them,
/// plus which theme it is.
///
/// These colours are NOT written here. They come from `ui/theme/tokens.slint`
/// with every size report, because a copy of them in Rust is a copy that
/// drifts: the painted background was `#181818` while the block around it was
/// `#0d0e11`, which is the grey frame the owner saw. One source, one colour.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Skin {
    pub(super) dark: bool,
    background: Rgb,
    foreground: Rgb,
}

impl Skin {
    pub(super) fn of(dark: bool, background: slint::Color, foreground: slint::Color) -> Self {
        Self {
            dark,
            background: rgb(background),
            foreground: rgb(foreground),
        }
    }
}

fn rgb(c: slint::Color) -> Rgb {
    Rgb(c.red(), c.green(), c.blue())
}

/// The palette for a theme, with the background and text the interface chose.
///
/// The sixteen ANSI colours stay in Rust: they are a palette a program asks
/// for by index, not a decision of the interface theme. The background, the
/// text and the cursor are the theme's, so changing a token moves the
/// terminal with the rest of the window.
pub(super) fn theme_for(skin: Skin) -> Theme {
    let mut theme = if skin.dark {
        Theme::dark()
    } else {
        Theme::light()
    };
    theme.background = skin.background;
    theme.foreground = skin.foreground;
    theme.cursor = skin.foreground;
    theme.cursor_text = skin.background;
    theme
}
