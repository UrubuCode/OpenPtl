//! Painting the editor into whichever window shows it.

use cosmic_text::Color;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

use super::editor_flow::OPEN;
use super::editor_host::with_host;
use super::{AppWindow, Theme};
use crate::libs::editor::Palette;

/// Rasterizes the editor and publishes the image to whichever window shows it.
pub(super) fn draw(window: &AppWindow) {
    with_host(window, |store, theme| {
        let palette = palette(theme);
        let dark = theme.get_dark();

        OPEN.with(|slot| {
            let mut slot = slot.borrow_mut();
            let Some(editor) = slot.as_mut() else {
                return;
            };

            // The highlighting follows the theme: switching to light with the dark
            // colours would leave the comments unreadable on white paper.
            editor.set_dark(dark);

            let (width, height) = editor.size();
            if width == 0 || height == 0 {
                return;
            }

            let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
            editor.render_into(palette, buffer.make_mut_bytes());
            store.set_surface(Image::from_rgba8(buffer));
            store.set_dirty(editor.dirty());

            let (line, column) = editor.cursor();
            store.set_cursor(format!("{line}:{column}").into());
        });
    });
}

/// The editor's colours, taken from the theme in force.
fn palette(theme: &Theme) -> Palette {
    Palette {
        background: to_color(theme.get_terminal_bg()),
        text: to_color(theme.get_terminal_fg()),
        cursor: to_color(theme.get_accent()),
        // The selection is translucent: opaque, it would erase the highlighting underneath.
        selection: with_alpha(to_color(theme.get_accent()), 110),
        selected_text: to_color(theme.get_text_primary()),
    }
}

fn to_color(color: slint::Color) -> Color {
    Color::rgba(color.red(), color.green(), color.blue(), color.alpha())
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    Color::rgba(color.r(), color.g(), color.b(), alpha)
}
