//! The remote text editor, wired to the `FileStore`.
//!
//! The editor lives here and not in the block because the block is a view: Slint
//! receives only the already rasterized image and returns keys and clicks. One
//! editor at a time, on purpose — opening two would need one per session, and that
//! waits for the per-session state the rest of the workspace also waits for.

use std::cell::RefCell;
use std::sync::Arc;

use cosmic_text::{Action, Color, Motion};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

use super::{AppWindow, BlockKind, FileStore, Theme};
use crate::backend::Backend;
use crate::libs::editor::{Palette, TextEditor};

thread_local! {
    static OPEN: RefCell<Option<TextEditor>> = const { RefCell::new(None) };
    /// The size the view measured last.
    ///
    /// Kept here because the measurement arrives while the file is still being read:
    /// without it, the editor would be born with zero area and the first paint would
    /// come out empty until the user touched the window.
    /// The session the open file belongs to. Saving writes THERE, not to
    /// whichever session happened to open last.
    static EDITING: RefCell<String> = const { RefCell::new(String::new()) };
    static LAST_SIZE: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// The editor's font body, in pixels.
const FONT_SIZE: f32 = 14.0;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_editor_open_requested(move |session, path| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            open(&window, Arc::clone(&facade), &session, &path);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_resized(move |width, height| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            LAST_SIZE.with(|size| size.set((width.max(1) as u32, height.max(1) as u32)));
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.resize(width.max(1) as u32, height.max(1) as u32);
                }
            });
            draw(&window);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_key_pressed(move |text, ctrl, shift| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(action) = to_action(&text, ctrl, shift) else {
                return;
            };
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.act(action);
                }
            });
            draw(&window);
        });

    let handle = window.as_weak();
    window.global::<FileStore>().on_editor_clicked(move |x, y| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        OPEN.with(|slot| {
            if let Some(editor) = slot.borrow_mut().as_mut() {
                editor.act(Action::Click { x, y });
            }
        });
        draw(&window);
    });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_scrolled(move |delta| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.scroll(delta);
                }
            });
            draw(&window);
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_editor_save_requested(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            save(&window, &facade);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_close_requested(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            OPEN.with(|slot| *slot.borrow_mut() = None);
            let store = window.global::<FileStore>();
            store.set_editor_path("".into());
            store.set_editor_dirty(false);
            store.set_editor_message("".into());
        });
}

/// Opens a remote file in the editor and creates the block that shows it.
fn open(window: &AppWindow, backend: Arc<Backend>, session: &str, path: &str) {
    // Double click obeys the choice in Settings. Always opening in the built-in one
    // would force whoever prefers their own editor to go through the menu every
    // time, which is the friction the preference exists to remove.
    let preferred = crate::libs::preferences::load().editor;
    if !preferred.is_empty() {
        super::external_edit_flow::open_with(window, &backend, session, path, &preferred);
        return;
    }

    open_internal(window, backend, session, path)
}

/// Opens in the built-in editor.
fn open_internal(window: &AppWindow, backend: Arc<Backend>, session: &str, path: &str) {
    let session = session.to_string();
    EDITING.with(|slot| slot.borrow_mut().clone_from(&session));
    let store = window.global::<FileStore>();

    // The block opens NOW. Reading a file over SSH takes as long as the network
    // takes, and waiting here froze the whole window with nothing on screen saying
    // the double click had registered.
    OPEN.with(|slot| *slot.borrow_mut() = None);
    store.set_editor_path(path.into());
    store.set_editor_dirty(false);
    store.set_editor_message("".into());
    store.set_editor_loading(true);
    store.set_editor_surface(slint::Image::default());

    let name = path.rsplit('/').next().unwrap_or(path);
    let connection = backend.session_profile(&session).unwrap_or_default();
    let saved = super::workspace_flow::connection_name(&backend, &connection);
    super::workspace_flow::open_session_block(
        window,
        &session,
        name,
        &connection,
        &saved,
        BlockKind::Editor,
    );

    let handle = window.as_weak();
    let target = path.to_string();
    std::thread::spawn(move || {
        let outcome = backend.sftp_read_text(&session, &target);
        let _ = handle.upgrade_in_event_loop(move |window| {
            let store = window.global::<FileStore>();
            store.set_editor_loading(false);

            match outcome {
                Ok(contents) => {
                    OPEN.with(|slot| {
                        *slot.borrow_mut() = Some(TextEditor::open(&target, &contents, FONT_SIZE));
                    });
                    // The size was already measured by the view while it loaded.
                    let (width, height) = LAST_SIZE.with(|size| size.get());
                    OPEN.with(|slot| {
                        if let Some(editor) = slot.borrow_mut().as_mut() {
                            editor.resize(width.max(1), height.max(1));
                        }
                    });
                    draw(&window);
                }
                // The refusal stays in the editor's own block: the user asked to open THIS
                // file, and that is where they are looking.
                Err(error) => store.set_editor_message(format!("{error}").into()),
            }
        });
    });
}

fn save(window: &AppWindow, backend: &Backend) {
    let session = EDITING.with(|slot| slot.borrow().clone());
    let store = window.global::<FileStore>();

    let Some((path, text)) = OPEN.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|editor| (editor.path().to_string(), editor.text()))
    }) else {
        return;
    };

    match backend.sftp_write_text(&session, &path, &text) {
        Ok(()) => {
            OPEN.with(|slot| {
                if let Some(editor) = slot.borrow_mut().as_mut() {
                    editor.mark_saved();
                }
            });
            store.set_editor_dirty(false);
            store.set_editor_message("Salvo.".into());
        }
        Err(error) => store.set_editor_message(format!("{error}").into()),
    }
}

/// Rasterizes the editor and publishes the image.
fn draw(window: &AppWindow) {
    let palette = palette(window);
    let store = window.global::<FileStore>();

    let dark = window.global::<Theme>().get_dark();

    OPEN.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(editor) = slot.as_mut() else {
            return;
        };

        // The highlighting follows the theme: switching to light with the dark colours
        // would leave the comments unreadable on white paper.
        editor.set_dark(dark);

        let (width, height) = editor.size();
        if width == 0 || height == 0 {
            return;
        }

        let pixels = editor.render(palette);
        let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, width, height);
        store.set_editor_surface(Image::from_rgba8(buffer));
        store.set_editor_dirty(editor.dirty());

        let (line, column) = editor.cursor();
        store.set_editor_cursor(format!("{line}:{column}").into());
    });
}

/// The editor's colours, taken from the theme in force.
fn palette(window: &AppWindow) -> Palette {
    let theme = window.global::<Theme>();
    Palette {
        background: to_color(theme.get_terminal_bg()),
        text: to_color(theme.get_terminal_fg()),
        cursor: to_color(theme.get_accent()),
        // The selection is translucent: opaque, it would erase the highlighting underneath.
        selection: with_alpha(to_color(theme.get_accent()), 70),
        selected_text: to_color(theme.get_text_primary()),
    }
}

fn to_color(color: slint::Color) -> Color {
    Color::rgba(color.red(), color.green(), color.blue(), color.alpha())
}

fn with_alpha(color: Color, alpha: u8) -> Color {
    Color::rgba(color.r(), color.g(), color.b(), alpha)
}

/// Translates a Slint key into an editor action.
///
/// The codes are the same ones the terminal uses, and they are in
/// `libs/terminal_keys.rs`; here they become movement instead of bytes.
fn to_action(text: &str, ctrl: bool, shift: bool) -> Option<Action> {
    let first = text.chars().next()?;

    let motion = match first {
        '\u{F700}' => Some(Motion::Up),
        '\u{F701}' => Some(Motion::Down),
        '\u{F702}' => Some(if ctrl {
            Motion::PreviousWord
        } else {
            Motion::Left
        }),
        '\u{F703}' => Some(if ctrl {
            Motion::NextWord
        } else {
            Motion::Right
        }),
        '\u{F729}' => Some(Motion::Home),
        '\u{F72B}' => Some(Motion::End),
        '\u{F72C}' => Some(Motion::PageUp),
        '\u{F72D}' => Some(Motion::PageDown),
        _ => None,
    };

    if let Some(motion) = motion {
        return Some(Action::Motion(motion));
    }

    match first {
        // Backspace erases backwards; Delete erases forwards. The two used to fall in the
        // same place, and the Delete key did not do what it says.
        '\u{0008}' => Some(Action::Backspace),
        '\u{007f}' => Some(Action::Delete),
        '\u{000a}' | '\u{000d}' => Some(Action::Enter),
        '\u{0009}' => Some(if shift {
            Action::Unindent
        } else {
            Action::Indent
        }),
        '\u{001b}' => Some(Action::Escape),
        // Ctrl held is a shortcut, not text: letting it through would write the control
        // character inside the file.
        _ if ctrl => None,
        _ if first.is_control() => None,
        _ => Some(Action::Insert(first)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ctrl held does not write: without this a Ctrl+S would write a U+0013 into the
    /// file before saving.
    #[test]
    fn a_shortcut_never_becomes_text() {
        assert!(to_action("s", true, false).is_none());
        assert!(to_action("\u{13}", true, false).is_none());
        assert!(matches!(
            to_action("s", false, false),
            Some(Action::Insert('s'))
        ));
    }

    #[test]
    fn the_arrows_move_instead_of_typing() {
        assert!(matches!(
            to_action("\u{F700}", false, false),
            Some(Action::Motion(Motion::Up))
        ));
        assert!(matches!(
            to_action("\u{F702}", true, false),
            Some(Action::Motion(Motion::PreviousWord))
        ));
    }

    /// Tab with Shift takes one level off, which is what every editor does.
    #[test]
    fn tab_indents_and_shift_tab_does_the_opposite() {
        assert!(matches!(
            to_action("\t", false, false),
            Some(Action::Indent)
        ));
        assert!(matches!(
            to_action("\t", false, true),
            Some(Action::Unindent)
        ));
    }
}
