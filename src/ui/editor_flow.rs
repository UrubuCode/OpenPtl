//! The remote text editor, wired to the `FileStore`.
//!
//! The editor lives here and not in the block because the block is a view: Slint
//! receives only the already rasterized image and returns keys and clicks. One
//! editor at a time, on purpose — opening two would need one per session, and that
//! waits for the per-session state the rest of the workspace also waits for.

use std::cell::RefCell;
use std::sync::Arc;

use cosmic_text::{Action, Color};
use slint::{ComponentHandle, Image, Model, Rgba8Pixel, SharedPixelBuffer};

use super::{AppWindow, BlockKind, FileStore, Theme, WorkspaceStore};
use crate::backend::Backend;
use crate::lang;
use crate::libs::editor::{to_action, Palette, Requests, TextEditor, Ticket};

thread_local! {
    static OPEN: RefCell<Option<TextEditor>> = const { RefCell::new(None) };
    /// The size the view measured last.
    ///
    /// Kept here because the measurement arrives while the file is still being read:
    /// without it, the editor would be born with zero area and the first paint would
    /// come out empty until the user touched the window.
    /// The file the user asked for last: session AND path, plus a serial. Saving
    /// writes THERE, and a read that arrives for anything else is discarded.
    static REQUESTS: RefCell<Requests> = RefCell::new(Requests::default());
    /// A save is on its way; a second one would race the first.
    static SAVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Close the editor when the save in flight succeeds.
    static CLOSE_AFTER_SAVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
        .on_editor_key_pressed(move |text, ctrl, alt, shift| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(action) = to_action(&text, ctrl, alt, shift) else {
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
            save(&window, &facade, false);
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_editor_save_and_close_requested(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            save(&window, &facade, true);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_close_cancelled(move || {
            if let Some(window) = handle.upgrade() {
                window
                    .global::<FileStore>()
                    .set_editor_close_block("".into());
            }
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_close_requested(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            discard(&window);
        });
}

/// Throws the open file away, and with it every answer still in flight. If a
/// block close was waiting for this decision, it goes through now.
fn discard(window: &AppWindow) {
    let store = window.global::<FileStore>();
    let waiting = store.get_editor_close_block();
    reset(window);
    if !waiting.is_empty() {
        window
            .global::<WorkspaceStore>()
            .invoke_block_closed(waiting);
    }
}

fn reset(window: &AppWindow) {
    OPEN.with(|slot| *slot.borrow_mut() = None);
    REQUESTS.with(|requests| requests.borrow_mut().cancel());
    CLOSE_AFTER_SAVE.with(|flag| flag.set(false));
    let store = window.global::<FileStore>();
    store.set_editor_path("".into());
    store.set_editor_dirty(false);
    store.set_editor_message("".into());
    store.set_editor_loading(false);
    store.set_editor_close_block("".into());
    store.set_editor_surface(Image::default());
}

/// Called before a block goes away. Returns true when the close must wait.
///
/// Closing an editor block with unsaved edits asks first; the choice comes back
/// through `editor-close-requested` (discard), `editor-save-and-close-requested`
/// or `editor-close-cancelled`. A clean editor is released on the spot.
pub fn guard_close(window: &AppWindow, block_id: &str) -> bool {
    let is_editor = window
        .global::<WorkspaceStore>()
        .get_blocks()
        .iter()
        .any(|block| block.id == block_id && block.kind == BlockKind::Editor);
    if !is_editor {
        return false;
    }

    let dirty = OPEN.with(|slot| slot.borrow().as_ref().is_some_and(|editor| editor.dirty()));
    if dirty {
        window
            .global::<FileStore>()
            .set_editor_close_block(block_id.into());
        return true;
    }

    reset(window);
    false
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
    let store = window.global::<FileStore>();

    // One editor, one file: opening another over unsaved edits would throw them away
    // without a word.
    if OPEN.with(|slot| slot.borrow().as_ref().is_some_and(|editor| editor.dirty())) {
        super::files_ops::report(
            window,
            &session,
            lang::tr("Save or close the file that is open in the editor first."),
        );
        return;
    }

    let ticket = REQUESTS.with(|requests| requests.borrow_mut().begin(&session, path));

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
            // The user may have opened something else, or closed the editor, while
            // this was being read. Installing the answer would put this file's text
            // under another file's identity, and the next save would write it there.
            if !REQUESTS.with(|requests| requests.borrow().accepts(&ticket)) {
                return;
            }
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

/// Writes the file back, off the interface thread.
fn save(window: &AppWindow, backend: &Arc<Backend>, then_close: bool) {
    let store = window.global::<FileStore>();
    if SAVING.with(|flag| flag.get()) {
        return;
    }
    let Some(ticket) = REQUESTS.with(|requests| requests.borrow().current().cloned()) else {
        return;
    };
    let Some(text) = OPEN.with(|slot| slot.borrow().as_ref().map(|editor| editor.text())) else {
        return;
    };

    SAVING.with(|flag| flag.set(true));
    CLOSE_AFTER_SAVE.with(|flag| flag.set(then_close));
    store.set_editor_message(lang::tr("Saving...").into());

    let backend = Arc::clone(backend);
    let handle = window.as_weak();
    std::thread::spawn(move || {
        let outcome = backend.sftp_write_text(&ticket.session, &ticket.path, &text);
        let _ = handle.upgrade_in_event_loop(move |window| {
            SAVING.with(|flag| flag.set(false));
            finish_save(
                &window,
                &ticket,
                text,
                outcome.map_err(|error| error.to_string()),
            );
        });
    });
}

fn finish_save(window: &AppWindow, ticket: &Ticket, text: String, outcome: Result<(), String>) {
    // Another file took the editor over meanwhile: this result is about a document
    // that is no longer on screen.
    if !REQUESTS.with(|requests| requests.borrow().accepts(ticket)) {
        return;
    }
    let store = window.global::<FileStore>();
    let close = CLOSE_AFTER_SAVE.with(|flag| flag.replace(false));

    match outcome {
        Ok(()) => {
            let dirty = OPEN.with(|slot| {
                let mut slot = slot.borrow_mut();
                let editor = slot.as_mut()?;
                editor.mark_saved_as(text);
                Some(editor.dirty())
            });
            store.set_editor_dirty(dirty.unwrap_or(false));
            store.set_editor_message(lang::tr("Saved.").into());
            if close && dirty == Some(false) {
                discard(window);
            } else {
                store.set_editor_close_block("".into());
            }
        }
        // The write truncates first, so a failure halfway can leave the remote file
        // cut short. The edits stay here, marked as modified.
        Err(error) => {
            store.set_editor_close_block("".into());
            store.set_editor_message(
                lang::tr_args(
                    "Could not save: {}. The file on the server may be incomplete; your edits are still here.",
                    &[&error],
                )
                .into(),
            );
        }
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
