//! Where the editor is shown, and what the person sees of it besides the picture.
//!
//! The document lives in `editor_flow.rs`. It is shown in exactly one place at a
//! time: a block of the workspace, or the editor's own window. Both read an
//! `EditorStore`, and **globals are not shared between windows**, so this module
//! decides which window's instance Rust writes into, and keeps the few things
//! that are not the document (the path on the bar, the message, the question
//! "save, discard or cancel?") on the Rust side so that a new host can be filled
//! in from scratch. Moving the editor is destroying one host and building the
//! other, never moving a live component.

use std::cell::RefCell;

use slint::{ComponentHandle, Image};

use super::{AppWindow, EditorStore, EditorWindow, Theme};

thread_local! {
    /// The editor's window, when that is where the editor is.
    static WINDOW: RefCell<Option<EditorWindow>> = const { RefCell::new(None) };
    static VIEW: RefCell<View> = RefCell::new(View::default());
    static ASK: RefCell<Ask> = const { RefCell::new(Ask::None) };
}

/// What the bar shows besides the picture.
#[derive(Default, Clone)]
pub(super) struct View {
    pub path: String,
    pub message: String,
    pub loading: bool,
}

/// What is waiting on the answer to "this file has unsaved changes".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum Ask {
    #[default]
    None,
    /// Closing this block of the workspace.
    Block(String),
    /// Closing the editor's own window.
    Window,
    /// Closing the application.
    Quit,
}

impl Ask {
    /// What the interface reads: anything but empty raises the question.
    fn marker(&self) -> String {
        match self {
            Self::None => String::new(),
            Self::Block(id) => id.clone(),
            Self::Window => "window".to_string(),
            Self::Quit => "quit".to_string(),
        }
    }
}

/// Runs `f` on the `EditorStore` and `Theme` of whichever window shows the editor.
pub(super) fn with_host<R>(main: &AppWindow, f: impl FnOnce(&EditorStore, &Theme) -> R) -> R {
    match window() {
        Some(window) => f(&window.global::<EditorStore>(), &window.global::<Theme>()),
        None => f(&main.global::<EditorStore>(), &main.global::<Theme>()),
    }
}

/// The editor's window, when that is where the editor is.
pub(super) fn window() -> Option<EditorWindow> {
    WINDOW.with(|slot| slot.borrow().as_ref().map(ComponentHandle::clone_strong))
}

/// Puts a window in or takes it out of the slot. Returns the previous one so the
/// caller hides it: dropping a visible window is not closing it.
pub(super) fn replace_window(next: Option<EditorWindow>) -> Option<EditorWindow> {
    WINDOW.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), next))
}

pub(super) fn windowed() -> bool {
    WINDOW.with(|slot| slot.borrow().is_some())
}

/// Changes what the bar shows and writes it to the host.
pub(super) fn update(main: &AppWindow, change: impl FnOnce(&mut View)) {
    VIEW.with(|view| change(&mut view.borrow_mut()));
    push(main);
}

pub(super) fn set_ask(main: &AppWindow, next: Ask) {
    ASK.with(|slot| *slot.borrow_mut() = next);
    push(main);
}

/// Takes the pending question away and returns what it was.
pub(super) fn take_ask(main: &AppWindow) -> Ask {
    let taken = ASK.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
    push(main);
    taken
}

/// Writes the Rust-held state into the host. Called after every change and
/// whenever the host itself changes, which is what fills a new one in.
pub(super) fn push(main: &AppWindow) {
    let view = VIEW.with(|view| view.borrow().clone());
    let marker = ASK.with(|slot| slot.borrow().marker());
    let windowed = windowed();
    with_host(main, |store, _| {
        store.set_path(view.path.as_str().into());
        store.set_message(view.message.as_str().into());
        store.set_loading(view.loading);
        store.set_close_block(marker.as_str().into());
        store.set_windowed(windowed);
    });
}

/// Nothing is open any more: the bar, the picture and the question go.
pub(super) fn clear(main: &AppWindow) {
    VIEW.with(|view| *view.borrow_mut() = View::default());
    ASK.with(|slot| *slot.borrow_mut() = Ask::None);
    push(main);
    with_host(main, |store, _| {
        store.set_dirty(false);
        store.set_cursor("".into());
        store.set_surface(Image::default());
    });
}
