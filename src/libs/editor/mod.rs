//! Remote text editor, drawn by `cosmic-text`.
//!
//! Slint does not style text per run: its `TextEdit` paints the whole box
//! a single colour. That is why the editor rasterizes into a pixel buffer
//! that Slint shows as an image — that is how the previous version of the
//! product worked, and it remains the shortest path to highlighting.
//!
//! cosmic-text's `SyntaxEditor` would do almost all of this on its own, and it was left
//! out: it wires up syntect with the default features, which bring Oniguruma,
//! a C library. This project's tree has no new C, and it will not start
//! having it for an editor. The highlighting comes from syntect with
//! `regex-fancy`, applied by hand.
//!
//! What lives where: `edit.rs` is every way to change the text or move the
//! cursor, `pointer.rs` the mouse, `history.rs` undo, `render.rs` the picture,
//! `keys.rs` the table from key to command and `paste.rs` what may come in from
//! the clipboard. The clipboard itself and the server belong to the caller: this
//! module never touches either.

mod edit;
mod highlight;
mod history;
mod indent;
mod keys;
mod paste;
mod pointer;
mod render;
mod request;
mod shared;

#[cfg(test)]
mod tests;

use cosmic_text::{Attrs, Buffer, Edit, Editor, Family, LineEnding, Metrics, Shaping};

pub use highlight::Palette;
pub use keys::{to_command, Command};
pub use paste::Refused;
pub use request::{Requests, Ticket};

/// A file open for editing.
pub struct TextEditor {
    shared: shared::Handle,
    /// Reached only through `live()`, which clamps the cursor and the selection
    /// first: nothing else in this module touches it.
    ed: Editor<'static>,
    history: history::History,
    clicks: pointer::ClickTracker,
    /// The remote path, which also says which grammar to use.
    path: String,
    /// The one line ending the whole file used, when it used only one. Lines the
    /// user adds then follow it; a file that mixed endings keeps each line's own.
    uniform_ending: Option<LineEnding>,
    /// How many characters `open` replaced because the shaper cannot take them.
    replaced: usize,
    /// The font body in logical pixels; the drawn size is this times `scale`.
    font_size: f32,
    scale: f32,
    width: u32,
    height: u32,
    dark: bool,
    /// The colours in the lines' attributes are out of date with the text or theme.
    needs_restyle: bool,
    /// What Tab writes. Taken from the file, see `indent`.
    indent: indent::Indent,
    /// A button is held after a press inside the text.
    dragging: bool,
}

/// Height of the line relative to the font body.
const LINE_SPACING: f32 = 1.35;

/// The width of a tab stop, in columns.
const TAB_WIDTH: u16 = 4;

impl TextEditor {
    /// Opens a content. `path` decides the highlighting grammar.
    pub fn open(path: &str, contents: &str, font_size: f32) -> Self {
        let shared = shared::handle();
        let metrics = Metrics::new(font_size, font_size * LINE_SPACING);
        let mut buffer = Buffer::new_empty(metrics);
        // The file is hostile input: see `paste::from_file` for what it removes.
        let (contents, replaced) = paste::from_file(contents);
        buffer.set_text(
            &contents,
            &Attrs::new().family(Family::Monospace),
            Shaping::Advanced,
            None,
        );
        let indent = indent::detect(path, &contents);
        // A level of spaces is also what one Tab key press advances by.
        buffer.set_tab_width(match indent {
            indent::Indent::Spaces(width) => width,
            indent::Indent::Tabs => TAB_WIDTH,
        });

        let uniform_ending = uniform_ending(&buffer);
        let mut ed = Editor::new(buffer);
        // Enter keeps the indentation of the line it leaves.
        ed.set_auto_indent(true);
        Self {
            shared,
            ed,
            history: history::History::default(),
            clicks: pointer::ClickTracker::default(),
            path: path.to_string(),
            uniform_ending,
            replaced,
            font_size,
            scale: 1.0,
            width: 0,
            height: 0,
            dark: true,
            needs_restyle: true,
            indent,
            dragging: false,
        }
    }

    /// How many characters of the file were replaced on opening.
    pub fn replaced(&self) -> usize {
        self.replaced
    }

    /// The current text, ready to go back to the server.
    ///
    /// Each line keeps the ending it was read with, so a CRLF file comes back as
    /// CRLF and a file with no final newline comes back without one. Lines the
    /// user created carry the library's default (LF); in a file that used a single
    /// ending throughout, they take that one instead.
    pub fn text(&self) -> String {
        self.ed.with_buffer(|buffer| {
            let last = buffer.lines.len().saturating_sub(1);
            let mut out = String::new();
            for (index, line) in buffer.lines.iter().enumerate() {
                out.push_str(line.text());
                if index == last {
                    break;
                }
                let ending = match (self.uniform_ending, line.ending()) {
                    (Some(uniform), _) => uniform,
                    (None, LineEnding::None) => LineEnding::default(),
                    (None, own) => own,
                };
                out.push_str(ending.as_str());
            }
            out
        })
    }

    /// Size of the text in bytes, as it would be written back.
    pub fn byte_len(&self) -> usize {
        self.ed.with_buffer(|buffer| {
            let last = buffer.lines.len().saturating_sub(1);
            buffer
                .lines
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    if index == last {
                        return line.text().len();
                    }
                    let ending = match (self.uniform_ending, line.ending()) {
                        (Some(uniform), _) => uniform,
                        (None, LineEnding::None) => LineEnding::default(),
                        (None, own) => own,
                    };
                    line.text().len() + ending.as_str().len()
                })
                .sum()
        })
    }

    /// Changed since the last save (or since it was opened)?
    ///
    /// A state number, not a comparison with a copy of the file: undoing back to
    /// what was saved makes it clean again, and no second copy is kept.
    pub fn dirty(&self) -> bool {
        !self.history.is_clean()
    }

    /// The text to write and the number of the state it comes from. Hand the
    /// number back to [`Self::mark_saved`] when the write succeeds.
    pub fn snapshot(&mut self) -> (String, u64) {
        (self.text(), self.history.state())
    }

    /// The write of state `state` reached the server. Typing that happened while
    /// it was in flight is a later state, and stays marked as modified.
    pub fn mark_saved(&mut self, state: u64) {
        self.history.mark_saved(state);
    }

    /// Where the cursor is, in line and column, counting from 1.
    pub fn cursor(&self) -> (usize, usize) {
        let cursor = self.ed.cursor();
        let column = self.ed.with_buffer(|buffer| {
            buffer
                .lines
                .get(cursor.line)
                .map(|line| {
                    let text = line.text();
                    let mut end = cursor.index.min(text.len());
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text[..end].chars().count()
                })
                .unwrap_or(0)
        });
        (cursor.line + 1, column + 1)
    }

    /// Follows the product's theme.
    ///
    /// The highlighting has its own theme: the light one on a dark background loses contrast
    /// precisely on comments, which are already discreet on purpose. Switching
    /// forces a repaint, because the colours live in each line's attributes.
    pub fn set_dark(&mut self, dark: bool) {
        if self.dark != dark {
            self.dark = dark;
            self.needs_restyle = true;
        }
    }

    /// Scrolls the text.
    ///
    /// The sign is inverted: the wheel up gives a positive offset and must
    /// show the PREVIOUS lines, which is the opposite of moving the window.
    pub fn scroll(&mut self, delta_pixels: f32) {
        if delta_pixels == 0.0 {
            return;
        }
        self.act(cosmic_text::Action::Scroll {
            pixels: -delta_pixels,
        });
    }

    /// The drawing area, in physical pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Resizes the drawing area. `scale` is physical pixels per logical pixel:
    /// the font is drawn at that size so the text stays sharp on any screen.
    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let rescaled = (self.scale - scale).abs() > f32::EPSILON;
        if self.width == width && self.height == height && !rescaled {
            return;
        }
        self.width = width;
        self.height = height;
        self.scale = scale;

        let metrics = Metrics::new(
            self.font_size * scale,
            self.font_size * scale * LINE_SPACING,
        );
        self.live().with_buffer_mut(|buffer| {
            buffer.set_metrics_and_size(metrics, Some(width as f32), Some(height as f32));
        });
        self.needs_restyle |= rescaled;
    }
}

/// The ending every line of the file shares, if there is exactly one kind.
fn uniform_ending(buffer: &Buffer) -> Option<LineEnding> {
    let mut found = None;
    for line in &buffer.lines {
        match (line.ending(), found) {
            (LineEnding::None, _) => {}
            (ending, None) => found = Some(ending),
            (ending, Some(seen)) if ending != seen => return None,
            _ => {}
        }
    }
    found
}
