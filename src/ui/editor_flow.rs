//! The remote text editor: the document, and what happens to it.
//!
//! The editor lives here and not in a view because a view is replaceable: Slint
//! receives only the already rasterized image and returns keys and clicks, and the
//! same document is shown by a block of the workspace or by the editor's own
//! window (`editor_host.rs`, `editor_window.rs`). One document at a time, on
//! purpose: several files are the editor's tabs, which do not exist yet.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use slint::{ComponentHandle, Weak};

use super::editor_draw::draw;
use super::editor_host::{self, Ask};
use super::editor_save::save;
use super::{AppWindow, BlockKind, EditorStore, FileStore, SettingsStore, WorkspaceStore};
use crate::backend::Backend;
use crate::lang;
use crate::libs::editor::{Requests, TextEditor};
use crate::libs::preferences;

thread_local! {
    pub(super) static OPEN: RefCell<Option<TextEditor>> = const { RefCell::new(None) };
    /// The file the user asked for last: session AND path, plus a serial. Saving
    /// writes THERE, and a read that arrives for anything else is discarded.
    pub(super) static REQUESTS: RefCell<Requests> = RefCell::new(Requests::default());
    /// A save is on its way; a second one would race the first.
    pub(super) static SAVING: Cell<bool> = const { Cell::new(false) };
    /// Finish the pending question when the save in flight succeeds.
    pub(super) static CLOSE_AFTER_SAVE: Cell<bool> = const { Cell::new(false) };
    /// The size the view measured last.
    ///
    /// Kept here because the measurement arrives while the file is still being read:
    /// without it, the editor would be born with zero area and the first paint would
    /// come out empty until the user touched the window.
    static LAST_SIZE: Cell<(u32, u32, f32)> = const { Cell::new((0, 0, 1.0)) };
}

/// The editor's font body, in pixels.
const FONT_SIZE: f32 = 14.0;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    bind_store(
        &window.global::<EditorStore>(),
        window.as_weak(),
        Arc::clone(&backend),
    );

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

    // Where the editor opens is a setting, and changing it moves a file that is
    // already open: the person who flips it expects to see the effect.
    let store = window.global::<SettingsStore>();
    store.set_editor_as_block(preferences::load().editor_as_block);
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_editor_as_block_chosen(move |as_block| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        // Failing to store keeps the choice for this run: it is already on screen.
        let _ = preferences::set_editor_as_block(as_block);
        relocate(&window, &facade, as_block);
    });

    // Alt+F4 and the taskbar close the window without going through our button.
    let handle = window.as_weak();
    window
        .window()
        .on_close_requested(move || match handle.upgrade() {
            Some(window) if guard_quit(&window) => slint::CloseRequestResponse::KeepWindowShown,
            _ => slint::CloseRequestResponse::HideWindow,
        });
}

/// Wires one window's `EditorStore`. Called for the main window and again for
/// the editor's window: each has its own instance, and both answer the same way.
pub(super) fn bind_store(store: &EditorStore, main: Weak<AppWindow>, backend: Arc<Backend>) {
    super::editor_input::bind(store, main.clone(), Arc::clone(&backend));

    let (handle, facade) = (main.clone(), Arc::clone(&backend));
    store.on_save_requested(move || {
        if let Some(window) = handle.upgrade() {
            save(&window, &facade, false);
        }
    });

    let (handle, facade) = (main.clone(), Arc::clone(&backend));
    store.on_save_and_close_requested(move || {
        if let Some(window) = handle.upgrade() {
            save(&window, &facade, true);
        }
    });

    let handle = main.clone();
    store.on_close_cancelled(move || {
        if let Some(window) = handle.upgrade() {
            // A save already asked for must not finish what was just cancelled.
            CLOSE_AFTER_SAVE.with(|flag| flag.set(false));
            editor_host::set_ask(&window, Ask::None);
        }
    });

    let (handle, facade) = (main.clone(), Arc::clone(&backend));
    store.on_close_requested(move || {
        if let Some(window) = handle.upgrade() {
            let ask = editor_host::take_ask(&window);
            proceed(&window, &facade, ask);
        }
    });

    let (handle, facade) = (main.clone(), Arc::clone(&backend));
    store.on_window_requested(move || {
        if let Some(window) = handle.upgrade() {
            relocate(&window, &facade, false);
        }
    });

    let (handle, facade) = (main, backend);
    store.on_dock_requested(move || {
        if let Some(window) = handle.upgrade() {
            relocate(&window, &facade, true);
        }
    });
}

/// Does what the answer to the question was waiting for.
pub(super) fn proceed(window: &AppWindow, backend: &Arc<Backend>, ask: Ask) {
    match ask {
        Ask::None => reset(window),
        Ask::Block(id) => {
            reset(window);
            // The block's own close now finds a clean editor and goes through.
            window
                .global::<WorkspaceStore>()
                .invoke_block_closed(id.into());
        }
        Ask::Window => finish_window(window, backend),
        Ask::Quit => {
            reset(window);
            super::editor_window::drop_window();
            let _ = window.hide();
        }
    }
}

/// The document is gone, and with it every answer still in flight.
fn reset(window: &AppWindow) {
    OPEN.with(|slot| *slot.borrow_mut() = None);
    REQUESTS.with(|requests| requests.borrow_mut().cancel());
    CLOSE_AFTER_SAVE.with(|flag| flag.set(false));
    editor_host::clear(window);
}

/// Closes the editor's window, and the session if nothing else shows it.
fn finish_window(window: &AppWindow, backend: &Arc<Backend>) {
    let session = current_session();
    reset(window);
    super::editor_window::drop_window();
    if let Some(session) = session {
        super::session_release::retire(window, backend, &[(session, BlockKind::Editor)]);
    }
}

/// The editor's own window asked to close (its button, Ctrl+W, Alt+F4).
pub(super) fn window_close_requested(window: &AppWindow, backend: &Arc<Backend>) {
    if is_dirty() {
        editor_host::set_ask(window, Ask::Window);
    } else {
        finish_window(window, backend);
    }
}

/// Called before a block goes away. Returns true when the close must wait.
///
/// Closing an editor block with unsaved edits asks first; the choice comes back
/// through `close-requested` (discard), `save-and-close-requested` or
/// `close-cancelled`. A clean editor is released on the spot.
///
/// The block is looked up in the workspace model and not in the interface's rows:
/// the rows hold only the tab on screen, and closing a tab that is not in front
/// used to find nothing, drop the edits and leave the editor refusing every file.
pub fn guard_close(window: &AppWindow, block_id: &str) -> bool {
    let tab = super::workspace_flow::with_workspaces(|state| {
        state.tabs.iter().find_map(|tab| {
            tab.blocks
                .iter()
                .any(|block| block.id == block_id && block.kind == BlockKind::Editor)
                .then(|| tab.id.clone())
        })
    });
    let Some(tab) = tab else {
        return false;
    };

    if is_dirty() {
        // The question is drawn inside the block, so the tab that holds it has to
        // be the one on screen.
        activate_tab(window, &tab);
        editor_host::set_ask(window, Ask::Block(block_id.to_string()));
        return true;
    }

    reset(window);
    false
}

/// Called before the application closes. Returns true when it must wait.
pub fn guard_quit(window: &AppWindow) -> bool {
    if is_dirty() {
        editor_host::set_ask(window, Ask::Quit);
        reveal(window);
        return true;
    }
    // The editor's window does not outlive the application: it would keep the
    // process alive with nothing else on screen.
    super::editor_window::drop_window();
    false
}

fn activate_tab(window: &AppWindow, tab: &str) {
    super::workspace_flow::STATE.with(|state| state.borrow_mut().active = tab.to_string());
    super::workspace_flow::publish(window);
}

/// Brings the editor in front: its window, or the tab that holds its block.
pub(super) fn reveal(window: &AppWindow) {
    if super::editor_window::show() {
        return;
    }
    let tab = super::workspace_flow::with_workspaces(|state| {
        state.tabs.iter().find_map(|tab| {
            tab.blocks
                .iter()
                .any(|block| block.kind == BlockKind::Editor)
                .then(|| tab.id.clone())
        })
    });
    if let Some(tab) = tab {
        activate_tab(window, &tab);
    }
}

/// Opens a remote file in the editor.
fn open(window: &AppWindow, backend: Arc<Backend>, session: &str, path: &str) {
    // Double click obeys the choice in Settings. Always opening in the built-in one
    // would force whoever prefers their own editor to go through the menu every
    // time, which is the friction the preference exists to remove.
    let preferred = preferences::load().editor;
    if !preferred.is_empty() {
        super::external_edit_flow::open_with(window, &backend, session, path, &preferred);
        return;
    }

    open_internal(window, backend, session, path)
}

/// Opens in the built-in editor, in the place the setting says.
fn open_internal(window: &AppWindow, backend: Arc<Backend>, session: &str, path: &str) {
    let session = session.to_string();

    // One editor, one file: opening another over unsaved edits would throw them away
    // without a word.
    if is_dirty() {
        super::files_ops::report(
            window,
            &session,
            lang::tr("Save or close the file that is open in the editor first."),
        );
        reveal(window);
        return;
    }

    // The file that is already open: show it instead of reading it again.
    let same = REQUESTS.with(|requests| {
        requests
            .borrow()
            .current()
            .is_some_and(|ticket| ticket.session == session && ticket.path == path)
    });
    if same && OPEN.with(|slot| slot.borrow().is_some()) {
        reveal(window);
        return;
    }

    let ticket = REQUESTS.with(|requests| requests.borrow_mut().begin(&session, path));
    OPEN.with(|slot| *slot.borrow_mut() = None);

    // The editor opens NOW. Reading a file over SSH takes as long as the network
    // takes, and waiting here froze the whole window with nothing on screen saying
    // the double click had registered.
    editor_host::clear(window);
    editor_host::update(window, |view| {
        view.path = path.to_string();
        view.loading = true;
    });
    host(
        window,
        &backend,
        &session,
        path,
        // A phone has one window.
        cfg!(phone) || preferences::load().editor_as_block,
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
            editor_host::update(&window, |view| view.loading = false);

            match outcome {
                Ok(contents) => {
                    OPEN.with(|slot| {
                        *slot.borrow_mut() = Some(TextEditor::open(&target, &contents, FONT_SIZE));
                    });
                    // The size was already measured by the view while it loaded.
                    let (width, height, scale) = LAST_SIZE.with(|size| size.get());
                    with_editor(|editor| editor.resize(width.max(1), height.max(1), scale));
                    draw(&window);
                    let replaced = with_editor(|editor| editor.replaced()).unwrap_or(0);
                    if replaced > 0 {
                        let note = lang::tr_args(
                            "{} unsupported separator(s) shown as �; saving writes them that way",
                            &[&replaced],
                        );
                        editor_host::update(&window, |view| view.message = note);
                    }
                }
                // The refusal stays in the editor's own view: the user asked to open
                // THIS file, and that is where they are looking.
                Err(error) => {
                    editor_host::update(&window, |view| view.message = format!("{error}"))
                }
            }
        });
    });
}

/// Puts the editor where it belongs: in its window, or as the one block.
///
/// Moving is destroying one host and building the other; the document stays in
/// Rust, so nothing is lost. There is never a block AND a window, and never two
/// blocks: the picture is made for ONE size, and two views of one document were
/// the first defect this editor had.
fn host(window: &AppWindow, backend: &Arc<Backend>, session: &str, path: &str, as_block: bool) {
    let released = if as_block {
        super::editor_window::drop_window();
        let released = remove_editor_blocks();
        let name = path.rsplit('/').next().unwrap_or(path);
        let connection = backend.session_profile(session).unwrap_or_default();
        let saved = super::workspace_flow::connection_name(backend, &connection);
        super::workspace_flow::open_session_block(
            window,
            session,
            name,
            &connection,
            &saved,
            BlockKind::Editor,
        );
        released
    } else {
        let released = remove_editor_blocks();
        super::editor_window::open(window, backend);
        super::workspace_flow::publish(window);
        released
    };
    editor_host::push(window);
    // Only now: the new host references the session, so it survives the old one.
    if !released.is_empty() {
        super::session_release::retire(window, backend, &released);
    }
}

/// Takes every editor block out of every tab. They are dropped without asking:
/// the caller has already made sure nothing is unsaved, or is moving the document.
fn remove_editor_blocks() -> Vec<(String, BlockKind)> {
    super::workspace_flow::STATE.with(|state| {
        let mut state = state.borrow_mut();
        let mut released = Vec::new();
        for tab in state.tabs.iter_mut() {
            let ids: Vec<String> = tab
                .blocks
                .iter()
                .filter(|block| block.kind == BlockKind::Editor)
                .map(|block| block.id.clone())
                .collect();
            for id in ids {
                if let Some(block) = tab.remove(&id) {
                    released.push((block.session, block.kind));
                }
            }
        }
        released
    })
}

/// Moves the open document to a block or to the window. Does nothing when there
/// is no document, or it is already there.
pub(super) fn relocate(window: &AppWindow, backend: &Arc<Backend>, as_block: bool) {
    let Some(ticket) = REQUESTS.with(|requests| requests.borrow().current().cloned()) else {
        return;
    };
    if as_block == !editor_host::windowed() {
        return;
    }
    // A question about closing the old host means nothing to the new one.
    CLOSE_AFTER_SAVE.with(|flag| flag.set(false));
    editor_host::set_ask(window, Ask::None);
    host(window, backend, &ticket.session, &ticket.path, as_block);
    draw(window);
}

fn is_dirty() -> bool {
    OPEN.with(|slot| slot.borrow().as_ref().is_some_and(|editor| editor.dirty()))
}

/// The session of the open document.
fn current_session() -> Option<String> {
    REQUESTS.with(|requests| {
        requests
            .borrow()
            .current()
            .map(|ticket| ticket.session.clone())
    })
}

/// Whether the editor's window is the one showing `session`'s file.
pub(super) fn window_holds(session: &str) -> bool {
    editor_host::windowed() && current_session().as_deref() == Some(session)
}

/// Runs `f` on the open editor, if there is one.
pub(super) fn with_editor<R>(f: impl FnOnce(&mut TextEditor) -> R) -> Option<R> {
    OPEN.with(|slot| slot.borrow_mut().as_mut().map(f))
}

/// The size the view measured last, kept for an editor that is born after it.
pub(super) fn set_last_size(width: u32, height: u32, scale: f32) {
    LAST_SIZE.with(|size| size.set((width, height, scale)));
}
