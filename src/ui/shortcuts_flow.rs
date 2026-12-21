//! Keyboard shortcuts: publishes the list, stores the changes and runs them.
//!
//! The table is `libs/shortcuts.rs`. Only what belongs to the interface lives
//! here: what the screen shows, what a key does, and the moment the user is
//! recording a new combination.

use std::cell::RefCell;
use std::collections::BTreeMap;

use slint::{ComponentHandle, Model, ModelRc, VecModel};

use super::WorkspaceStore;
use super::{
    AppWindow, ConnectionStore, SessionStore, SettingsStore, ShellStore, ShortcutRow, ShortcutStore,
};
use crate::lang;
use crate::libs::preferences;
use crate::libs::shortcuts::Shortcut;
use crate::libs::shortcuts::{self, Binding};

thread_local! {
    /// What the user changed. Kept in memory so a key press does not cost a
    /// disk read.
    static CUSTOM: RefCell<BTreeMap<String, Binding>> = const { RefCell::new(BTreeMap::new()) };
    /// The shortcut waiting for a key, if any.
    static CAPTURING: RefCell<Option<Shortcut>> = const { RefCell::new(None) };
    /// The window a terminal key acts on: `send_key` has no window of its own.
    static WINDOW: RefCell<Option<slint::Weak<AppWindow>>> = const { RefCell::new(None) };
}

pub fn bind(window: &AppWindow) {
    WINDOW.with(|slot| *slot.borrow_mut() = Some(window.as_weak()));
    CUSTOM.with(|custom| *custom.borrow_mut() = preferences::load().shortcuts);
    publish(window);

    let handle = window.as_weak();
    window
        .global::<ShortcutStore>()
        .on_capture_started(move |id| {
            if let Some(window) = handle.upgrade() {
                CAPTURING.with(|slot| *slot.borrow_mut() = Shortcut::parse(&id));
                window.global::<ShortcutStore>().set_capturing(id);
                window.global::<ShortcutStore>().set_message("".into());
            }
        });

    let handle = window.as_weak();
    window
        .global::<ShortcutStore>()
        .on_capture_cancelled(move || {
            if let Some(window) = handle.upgrade() {
                stop_capturing(&window);
            }
        });

    let handle = window.as_weak();
    window.global::<ShortcutStore>().on_captured(
        move |text: slint::SharedString, ctrl, shift, alt| {
            if let Some(window) = handle.upgrade() {
                capture(&window, &text, ctrl, shift, alt);
            }
        },
    );

    let handle = window.as_weak();
    window
        .global::<ShortcutStore>()
        .on_reset_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            CUSTOM.with(|custom| {
                custom.borrow_mut().remove(id.as_str());
            });
            store();
            publish(&window);
        });

    // A key nobody else wanted becomes a panel action, if there is a shortcut.
    let handle = window.as_weak();
    window
        .global::<ShellStore>()
        .on_shortcut_pressed(move |text, ctrl, shift, alt| {
            handle.upgrade().is_some_and(|window| {
                super::shortcuts_flow::panel_key(&window, &text, ctrl, shift, alt)
            })
        });
}

/// Stores the combination the user just pressed.
fn capture(window: &AppWindow, text: &str, ctrl: bool, shift: bool, alt: bool) {
    let Some(target) = CAPTURING.with(|slot| *slot.borrow()) else {
        return;
    };

    // Escape gives up. Without a way out the user would be stuck in a field
    // that swallows every key they tried to use to leave it.
    if text == "\u{1b}" {
        stop_capturing(window);
        return;
    }

    let Some(binding) = Binding::capture(text, ctrl, shift, alt) else {
        window.global::<ShortcutStore>().set_message(
            lang::tr("Use Ctrl or Alt together: a bare key belongs to the text.").into(),
        );
        return;
    };

    // Two shortcuts that answer to the same key somewhere would leave one of
    // them dead with nothing on screen saying why. The derived terminal form
    // counts: Ctrl+Shift+T as written is "new tab" inside a terminal.
    let taken = current().into_iter().find_map(|(other, existing)| {
        if other == target {
            return None;
        }
        shortcuts::clash((target, &binding), (other, &existing)).map(|terminal| (other, terminal))
    });

    if let Some((other, in_terminal)) = taken {
        window.global::<ShortcutStore>().set_message(
            lang::tr_args(
                "{} already uses {} in {}.",
                &[&other.label(), &binding.text(), &scope_label(in_terminal)],
            )
            .into(),
        );
        return;
    }

    let is_default = binding == target.default_binding();
    CUSTOM.with(|custom| {
        let mut custom = custom.borrow_mut();
        // Going back to the default erases the entry instead of storing it: that
        // way a default that changes in a future version still reaches whoever
        // never changed anything.
        if is_default {
            custom.remove(target.id());
        } else {
            custom.insert(target.id().to_string(), binding);
        }
    });

    store();
    stop_capturing(window);
    publish(window);
}

fn stop_capturing(window: &AppWindow) {
    CAPTURING.with(|slot| *slot.borrow_mut() = None);
    window.global::<ShortcutStore>().set_capturing("".into());
    window.global::<ShortcutStore>().set_message("".into());
}

fn store() {
    let snapshot = CUSTOM.with(|custom| custom.borrow().clone());
    // Failing to store does not undo anything: the shortcut already applies in
    // this session, and only the memory between sessions is lost.
    let _ = preferences::set_shortcuts(snapshot);
}

fn current() -> Vec<(Shortcut, Binding)> {
    CUSTOM.with(|custom| shortcuts::effective(&custom.borrow()))
}

fn publish(window: &AppWindow) {
    let rows: Vec<ShortcutRow> = current()
        .into_iter()
        .map(|(shortcut, binding)| {
            let fallback = shortcut.default_binding();
            ShortcutRow {
                id: shortcut.id().into(),
                label: shortcut.label().into(),
                // One list now; the field only says what the row cannot do
                // outside a terminal.
                scope: if shortcut.terminal_only() {
                    "terminal"
                } else {
                    "any"
                }
                .into(),
                keys: binding.text().into(),
                changed: binding != fallback,
                default_keys: fallback.text().into(),
            }
        })
        .collect();

    window
        .global::<ShortcutStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
}

/// A key nobody else wanted, on the panel. Returns whether it became an action.
///
/// Only what the focused item refused gets here — see `ui/main.slint`. That is
/// what stops a panel Ctrl+W from closing the block while the terminal is
/// receiving exactly that key.
pub fn panel_key(window: &AppWindow, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    // While recording a combination, every key belongs to the recording.
    if CAPTURING.with(|slot| slot.borrow().is_some()) {
        capture(window, text, ctrl, shift, alt);
        return true;
    }

    if let Some(index) = shortcuts::tab_digit(text, ctrl, shift, alt) {
        return select_tab(window, index);
    }

    match shortcuts::resolve(&current(), false, text, ctrl, shift, alt) {
        Some(action) => run(window, action),
        None => false,
    }
}

/// A key pressed with a terminal in focus. Returns whether an application
/// shortcut took it, so `send_key` keeps it from the shell. Copy and paste
/// are left to `terminal_action`, which needs the session.
pub fn terminal_app_key(text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
    let Some(window) = WINDOW.with(|slot| slot.borrow().as_ref().and_then(|weak| weak.upgrade()))
    else {
        return false;
    };

    if let Some(index) = shortcuts::tab_digit(text, ctrl, shift, alt) {
        return select_tab(&window, index);
    }

    match shortcuts::resolve(&current(), true, text, ctrl, shift, alt) {
        Some(Shortcut::TerminalCopy | Shortcut::TerminalPaste) | None => false,
        Some(action) => run(&window, action),
    }
}

/// The terminal-only shortcut this key triggers, if any.
pub fn terminal_action(text: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Shortcut> {
    shortcuts::resolve(&current(), true, text, ctrl, shift, alt)
}

/// Activates the nth tab through the same callback a click on it uses.
/// A digit with no such tab does nothing, and the key is not given to the shell.
fn select_tab(window: &AppWindow, index: usize) -> bool {
    let tabs = window.global::<WorkspaceStore>().get_tabs();
    if let Some(tab) = tabs.row_data(index) {
        window
            .global::<WorkspaceStore>()
            .invoke_tab_selected(tab.id);
    }
    true
}

/// Does what the shortcut says. Returns whether the key was used.
fn run(window: &AppWindow, action: Shortcut) -> bool {
    match action {
        Shortcut::NewConnection => window.global::<ConnectionStore>().invoke_create_requested(),
        Shortcut::NewTab => window.global::<WorkspaceStore>().invoke_tab_created(),
        Shortcut::TidyBlocks => window.global::<WorkspaceStore>().invoke_blocks_tidied(),
        Shortcut::CloseBlock => {
            // The active block is the one the list itself marks: its state
            // lives in the workspace Rust, and asking the list avoids a
            // second place keeping track of who is in front.
            let blocks = window.global::<WorkspaceStore>().get_blocks();
            let Some(active) = blocks.iter().find(|row| row.active) else {
                return false;
            };
            // `block-closed` takes the BLOCK id. Passing `session` made the
            // shortcut close nothing at all, in silence: the handler looked a
            // block up by an id no block has. The row carries both.
            window
                .global::<WorkspaceStore>()
                .invoke_block_closed(active.id.clone());
        }
        Shortcut::OpenSettings => window
            .global::<ShellStore>()
            .set_section(super::Section::Settings),
        Shortcut::LockVault => window.global::<SettingsStore>().invoke_lock_requested(),
        // Copy and paste need the session and run in `session_flow::send_key`.
        Shortcut::TerminalCopy | Shortcut::TerminalPaste => return false,
        // The terminal owns these. They act on the session the main window
        // has in front; a detached window reaches them through
        // `terminal_view_flow` instead, because it has no `SessionStore` of
        // this window's.
        Shortcut::TerminalSearch => window.global::<SessionStore>().invoke_terminal_search(),
        Shortcut::TerminalZoomIn => window.global::<SessionStore>().invoke_terminal_zoom_in(),
        Shortcut::TerminalZoomOut => window.global::<SessionStore>().invoke_terminal_zoom_out(),
        Shortcut::TerminalZoomReset => window.global::<SessionStore>().invoke_terminal_zoom_reset(),
    }

    true
}

/// The sentence for where a clash happens, for the one message that names it.
fn scope_label(in_terminal: bool) -> String {
    if in_terminal {
        lang::tr("Terminal")
    } else {
        lang::tr("Panel")
    }
}
