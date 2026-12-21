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

mod highlight;
mod keys;
mod request;

use cosmic_text::{
    Action, Attrs, Buffer, Color, Edit, Editor, Family, FontSystem, LineEnding, Metrics, Shaping,
    SwashCache,
};

pub use highlight::Palette;
pub use keys::to_action;
pub use request::{Requests, Ticket};

/// A file open for editing.
pub struct TextEditor {
    fonts: FontSystem,
    cache: SwashCache,
    editor: Editor<'static>,
    highlighter: highlight::Highlighter,
    /// The remote path, which also says which grammar to use.
    path: String,
    /// The content as it came from the server, to know whether it changed.
    original: String,
    /// The one line ending the whole file used, when it used only one. Lines the
    /// user adds then follow it; a file that mixed endings keeps each line's own.
    uniform_ending: Option<LineEnding>,
    width: u32,
    height: u32,
}

/// Height of the line relative to the font body.
const LINE_SPACING: f32 = 1.35;

impl TextEditor {
    /// Opens a content. `path` decides the highlighting grammar.
    pub fn open(path: &str, contents: &str, font_size: f32) -> Self {
        let fonts = FontSystem::new();
        let metrics = Metrics::new(font_size, font_size * LINE_SPACING);
        let buffer = Buffer::new_empty(metrics);
        let mut editor = Editor::new(buffer);

        editor.with_buffer_mut(|buffer| {
            buffer.set_text(
                contents,
                &Attrs::new().family(Family::Monospace),
                Shaping::Advanced,
                None,
            );
        });

        let uniform_ending = editor.with_buffer(uniform_ending);
        let mut editor = Self {
            fonts,
            cache: SwashCache::new(),
            editor,
            highlighter: highlight::Highlighter::new(),
            path: path.to_string(),
            original: contents.to_string(),
            uniform_ending,
            width: 0,
            height: 0,
        };

        editor.restyle();
        editor
    }

    /// The current text, ready to go back to the server.
    ///
    /// Each line keeps the ending it was read with, so a CRLF file comes back as
    /// CRLF and a file with no final newline comes back without one. Lines the
    /// user created carry the library's default (LF); in a file that used a single
    /// ending throughout, they take that one instead.
    pub fn text(&self) -> String {
        self.editor.with_buffer(|buffer| {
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

    /// Changed since it was opened?
    ///
    /// Compare the text, and do not count the edits: typing and erasing gives the
    /// file back as it was, and marking that as changed would make the user save
    /// for nothing — or hesitate to close for no reason.
    pub fn dirty(&self) -> bool {
        self.text() != self.original
    }

    /// `written` reached the server. It becomes the original, so typing that
    /// happened while the save was in flight stays marked as modified.
    pub fn mark_saved_as(&mut self, written: String) {
        self.original = written;
    }

    /// Where the cursor is, in line and column, counting from 1.
    pub fn cursor(&self) -> (usize, usize) {
        let cursor = self.editor.cursor();
        let column = self.editor.with_buffer(|buffer| {
            buffer
                .lines
                .get(cursor.line)
                .map(|line| {
                    line.text()[..cursor.index.min(line.text().len())]
                        .chars()
                        .count()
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
        if self.highlighter.is_dark() == dark {
            return;
        }
        self.highlighter.set_dark(dark);
        self.restyle();
    }

    /// Scrolls the text.
    ///
    /// The sign is inverted: the wheel up gives a positive offset and must
    /// show the PREVIOUS lines, which is the opposite of moving the window.
    pub fn scroll(&mut self, delta_pixels: i32) {
        if delta_pixels == 0 {
            return;
        }
        self.editor.action(
            &mut self.fonts,
            Action::Scroll {
                pixels: -delta_pixels as f32,
            },
        );
    }
    /// The drawing area, in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Resizes the drawing area.
    pub fn resize(&mut self, width: u32, height: u32) {
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;

        self.editor.with_buffer_mut(|buffer| {
            buffer.set_size(Some(width as f32), Some(height as f32));
        });
    }

    /// Applies an editing action.
    pub fn act(&mut self, action: Action) {
        self.editor.action(&mut self.fonts, action);

        // The highlighting is per line and depends on its content: redoing it only after
        // the action has changed the text keeps the colours up to date without holding
        // the key waiting for the parser.
        self.restyle();

        // Follows the cursor: the library scrolls to it only when asked to shape,
        // and nothing else asks.
        Edit::shape_as_needed(&mut self.editor, &mut self.fonts, false);
    }

    /// Reapplies the highlighting on all lines.
    ///
    /// Whole and not incremental: the parser state of a line depends on the
    /// previous ones — opening a block comment recolours the rest of the file —
    /// and a wrong incremental highlighting is worse than none.
    fn restyle(&mut self) {
        let path = self.path.clone();
        let highlighter = &mut self.highlighter;
        let fonts = &mut self.fonts;

        self.editor.with_buffer_mut(|buffer| {
            highlighter.apply(&path, buffer, fonts);
        });
    }

    /// Draws into an RGBA buffer, ready to become an image.
    ///
    /// Does it return premultiplied pixels? No: Slint expects straight RGBA, and the
    /// background is opaque, so the question does not arise.
    pub fn render(&mut self, palette: Palette) -> Vec<u8> {
        let width = self.width.max(1) as usize;
        let height = self.height.max(1) as usize;
        let mut pixels = vec![0u8; width * height * 4];

        let background = palette.background;
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[0] = background.r();
            pixel[1] = background.g();
            pixel[2] = background.b();
            pixel[3] = 255;
        }

        self.editor.draw(
            &mut self.fonts,
            &mut self.cache,
            palette.text,
            palette.cursor,
            palette.selection,
            palette.selected_text,
            |x, y, w, h, color| {
                blend(&mut pixels, width, height, x, y, w, h, color);
            },
        );

        pixels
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

/// Blends a colour rectangle into the buffer.
///
/// `cosmic-text` hands over the glyph already antialiased in the alpha, so the blending
/// has to be done here: writing the colour directly would leave the edge of the letters
/// jagged.
#[allow(clippy::too_many_arguments)]
fn blend(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    color: Color,
) {
    let alpha = color.a() as u32;
    if alpha == 0 {
        return;
    }

    for row in 0..h as i32 {
        let py = y + row;
        if py < 0 || py as usize >= height {
            continue;
        }

        for column in 0..w as i32 {
            let px = x + column;
            if px < 0 || px as usize >= width {
                continue;
            }

            let offset = (py as usize * width + px as usize) * 4;
            let target = &mut pixels[offset..offset + 4];
            target[0] = mix(target[0], color.r(), alpha);
            target[1] = mix(target[1], color.g(), alpha);
            target[2] = mix(target[2], color.b(), alpha);
            target[3] = 255;
        }
    }
}

fn mix(under: u8, over: u8, alpha: u32) -> u8 {
    ((over as u32 * alpha + under as u32 * (255 - alpha)) / 255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_survives_a_round_trip() {
        let editor = TextEditor::open("/etc/nginx.conf", "server {\n  listen 80;\n}", 14.0);
        assert_eq!(editor.text(), "server {\n  listen 80;\n}");
        assert!(!editor.dirty());
    }

    /// Typing and undoing gives the file back as it was, and that is NOT changed:
    /// marking it dirty would make the user save for nothing.
    #[test]
    fn returning_to_the_original_is_not_dirty() {
        let mut editor = TextEditor::open("/tmp/a.txt", "abc", 14.0);
        editor.act(Action::Insert('x'));
        assert!(editor.dirty());
        editor.act(Action::Backspace);
        assert!(!editor.dirty());
    }

    #[test]
    fn saving_makes_the_current_text_the_new_original() {
        let mut editor = TextEditor::open("/tmp/a.txt", "abc", 14.0);
        editor.act(Action::Insert('x'));
        assert!(editor.dirty());
        let written = editor.text();
        editor.mark_saved_as(written);
        assert!(!editor.dirty());
        assert_eq!(editor.text(), "xabc");
    }

    #[test]
    fn crlf_comes_back_as_crlf_and_is_not_modified() {
        let source = "a\r\nb\r\nc\r\n";
        let editor = TextEditor::open("/tmp/a.txt", source, 14.0);
        assert_eq!(editor.text(), source);
        assert!(!editor.dirty());
    }

    #[test]
    fn a_missing_final_newline_stays_missing() {
        let editor = TextEditor::open("/tmp/a.txt", "a\r\nb", 14.0);
        assert_eq!(editor.text(), "a\r\nb");
        assert!(!editor.dirty());
    }

    /// A line the user adds to a CRLF file is CRLF too.
    #[test]
    fn a_new_line_follows_the_file() {
        let mut editor = TextEditor::open("/tmp/a.txt", "a\r\nb", 14.0);
        editor.act(Action::Enter);
        assert_eq!(editor.text(), "\r\na\r\nb");
        assert!(editor.dirty());
    }

    /// A file that mixed endings gets each of them back, untouched.
    #[test]
    fn mixed_endings_are_preserved_line_by_line() {
        let source = "a\r\nb\nc\rd";
        let editor = TextEditor::open("/tmp/a.txt", source, 14.0);
        assert_eq!(editor.text(), source);
        assert!(!editor.dirty());
    }

    /// Typing while a save is in flight must not be marked as saved.
    #[test]
    fn typing_during_a_save_stays_modified() {
        let mut editor = TextEditor::open("/tmp/a.txt", "abc", 14.0);
        let written = editor.text();
        editor.act(Action::Insert('x'));
        editor.mark_saved_as(written);
        assert!(editor.dirty());
    }

    /// Blends over an opaque background: zero alpha writes nothing, full alpha replaces.
    #[test]
    fn a_glyph_edge_blends_instead_of_replacing() {
        assert_eq!(mix(0, 255, 0), 0);
        assert_eq!(mix(0, 255, 255), 255);
        assert_eq!(mix(0, 255, 128), 128);
        assert_eq!(mix(100, 200, 0), 100);
    }
}
