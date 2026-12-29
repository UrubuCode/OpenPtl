//! The terminal of each AI connection, so the user can watch live.
//!
//! Read-only: there is no shell on the other side, and each command is a
//! channel of its own. It goes away when the vault locks, because the output
//! may contain a secret.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::libs::terminal::Emulator;
use crate::libs::terminal_pointer::{Outcome, Pointer};
use crate::libs::terminal_render::Screen as Picture;

const DIM: &str = "\x1b[90m";
const CYAN: &str = "\x1b[36m";
const RED: &str = "\x1b[31m";
const RESET: &str = "\x1b[0m";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentScreen {
    /// The connection's id.
    pub id: String,
    pub title: String,
}

struct Screen {
    shown: AgentScreen,
    server: String,
    emulator: Emulator,
    open: bool,
    /// Does the next write start on a new line?
    fresh: bool,
}

#[derive(Default)]
pub(super) struct Screens {
    list: Mutex<Vec<Screen>>,
    revision: AtomicU64,
}

impl Screens {
    /// One screen per server: the new connection takes the place of the closed
    /// ones.
    pub(super) fn open(&self, id: &str, server: &str, title: &str) {
        let mut list = self.lock();
        list.retain(|screen| screen.open || screen.server != server);
        list.push(Screen {
            shown: AgentScreen {
                id: id.to_string(),
                title: title.to_string(),
            },
            server: server.to_string(),
            emulator: Emulator::new(100, 24),
            open: true,
            fresh: true,
        });
        drop(list);
        self.note(id, "AI connected. Closing this block cuts its access.");
    }

    /// A note of ours, in grey.
    pub(super) fn note(&self, id: &str, text: &str) {
        self.with(id, |screen| screen.line(&format!("{DIM}{text}{RESET}")));
    }

    /// The command, with everything in plain sight.
    pub(super) fn command(&self, id: &str, agent: &str, visible: &str) {
        let text = visible.replace('\n', "\r\n");
        self.with(id, |screen| {
            screen.line(&format!("{CYAN}{agent} >{RESET} {text}"));
        });
    }

    /// A piece of the output, as it arrived.
    pub(super) fn output(&self, id: &str, data: &[u8], error: bool) {
        let shown = printable(data);
        self.with(id, |screen| {
            if error {
                screen.emulator.feed(RED.as_bytes());
            }
            screen.emulator.feed(&shown);
            if error {
                screen.emulator.feed(RESET.as_bytes());
            }
            if let Some(last) = shown.last() {
                screen.fresh = *last == b'\n';
            }
        });
    }

    pub(super) fn close(&self, id: &str) {
        self.note(id, "Connection closed.");
        self.with(id, |screen| screen.open = false);
    }

    pub(super) fn remove(&self, id: &str) {
        self.lock().retain(|screen| screen.shown.id != id);
        self.changed();
    }

    pub(super) fn resize(&self, id: &str, cols: u16, rows: u16) {
        self.with(id, |screen| screen.emulator.resize(cols, rows));
    }

    pub(super) fn all(&self) -> Vec<AgentScreen> {
        let list = self.lock();
        list.iter().map(|screen| screen.shown.clone()).collect()
    }

    /// What the rasteriser draws for this connection: the same `Screen` a
    /// normal session produces. No cursor, because nobody types here.
    pub(super) fn screen(&self, id: &str) -> Option<Picture> {
        let mut list = self.lock();
        let found = list.iter_mut().find(|screen| screen.shown.id == id)?;
        let mut picture = found.emulator.screen_cached(false).clone();
        picture.cursor = None;
        Some(picture)
    }

    /// Applies a LOCAL gesture -- selection, copy, scroll -- and answers
    /// with text for the clipboard when the gesture produced some.
    ///
    /// Read-only means nothing reaches the SERVER, not that the person
    /// cannot copy what they are reading. Selecting and copying touch this
    /// emulator and the clipboard and send no byte anywhere: there is no
    /// shell on the other side of a screen, and no input channel to write
    /// to even if something tried. That is what keeps the block read-only
    /// by construction rather than by remembering not to wire a callback.
    pub(super) fn pointer(&self, id: &str, event: Pointer) -> Option<String> {
        let mut list = self.lock();
        let found = list.iter_mut().find(|screen| screen.shown.id == id)?;
        let Outcome { redraw, copy } = found.emulator.pointer(event);
        drop(list);
        if redraw {
            // The selection is drawn from the emulator, so the block has to
            // be asked to paint again or the highlight never appears.
            self.changed();
        }
        copy
    }

    pub(super) fn revision(&self) -> u64 {
        // Goes through the cleanup: locking is news to the screen too.
        drop(self.lock());
        self.revision.load(Ordering::Relaxed)
    }

    fn with(&self, id: &str, change: impl FnOnce(&mut Screen)) {
        let mut list = self.lock();
        if let Some(screen) = list.iter_mut().find(|screen| screen.shown.id == id) {
            change(screen);
            self.changed();
        }
    }

    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    /// Wipes every screen and says why. Called when the vault locks.
    ///
    /// **The screen stays**, and that is the change. It used to be discarded,
    /// which took the block with it, and the rule "a connection with no block
    /// is cut" then took the connection too — so locking the vault for a
    /// minute cost the AI its server, its block and whatever it was in the
    /// middle of. Locking takes away the right to ACT, which every request
    /// already enforces on its own by answering `LOCKED`.
    ///
    /// The CONTENTS still go, for the reason they always did: the output may
    /// carry a secret, and a locked vault must not leave it on screen. The
    /// scrollback goes with it (`\x1b[3J`), or the text would sit one scroll
    /// away and the wipe would be decoration.
    pub(super) fn vault_locked(&self) {
        let mut list = self.lock();
        for screen in list.iter_mut() {
            screen.emulator.feed(b"\x1b[2J\x1b[3J\x1b[H");
            screen.fresh = true;
            screen.line(&format!(
                "{DIM}Vault locked. Unlock OpenPtl to carry on — the connection is still open.{RESET}"
            ));
        }
        drop(list);
        self.changed();
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Screen>> {
        self.list.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Screen {
    fn line(&mut self, text: &str) {
        if !self.fresh {
            self.emulator.feed(b"\r\n");
        }
        self.emulator.feed(text.as_bytes());
        self.emulator.feed(b"\r\n");
        self.fresh = true;
    }
}

/// Strips the control characters from the output. An escape sequence could
/// clear the screen or move the cursor up and rewrite what the user is
/// checking.
fn printable(data: &[u8]) -> Vec<u8> {
    let mut shown = Vec::with_capacity(data.len());
    for byte in data {
        match byte {
            b'\n' => shown.extend_from_slice(b"\r\n"),
            b'\t' | b'\r' => shown.push(*byte),
            0..=0x1f | 0x7f => {}
            _ => shown.push(*byte),
        }
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(screens: &Screens, id: &str) -> Vec<String> {
        let mut lines = screens.screen(id).map(|s| s.lines()).unwrap_or_default();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        lines
    }

    #[test]
    fn output_cannot_rewrite_what_is_on_the_screen() {
        let screens = Screens::default();
        screens.open("a", "loja", "Loja");
        screens.command("a", "Claude", "rm -rf x⏎\nls");
        // Clear the screen, move the cursor up, erase the line.
        screens.output("a", b"one\n\x1b[2J\x1b[H\x1b[2Ktwo", false);
        screens.note("a", "finished");
        let shown = text(&screens, "a");
        assert_eq!(
            shown[1..5],
            ["Claude > rm -rf x⏎", "ls", "one", "[2J[H[2Ktwo"]
        );
        assert_eq!(shown[5], "finished", "on its own line");
    }

    #[test]
    fn a_new_connection_replaces_the_closed_one() {
        let screens = Screens::default();
        let ids = || -> Vec<String> { screens.all().into_iter().map(|s| s.id).collect() };
        screens.open("a", "loja", "Loja");
        screens.open("b", "loja", "Loja");
        assert_eq!(ids(), ["a", "b"], "an open one does not go away");
        screens.close("a");
        screens.open("c", "loja", "Loja");
        assert_eq!(ids(), ["b", "c"]);
    }

    /// Locking wipes what is on the screen and keeps the screen.
    ///
    /// Both halves matter and they used to be one. The screen was discarded,
    /// which took the block with it, and "a connection with no block is cut"
    /// then took the connection -- so locking for a minute cost the AI its
    /// server. Locking takes away the right to act, and nothing else.
    #[test]
    fn locking_wipes_the_screen_and_keeps_it() {
        let screens = Screens::default();
        screens.open("a", "loja", "Loja");
        screens.output("a", b"a-secret-from-the-output", false);
        let before = screens.revision();

        screens.vault_locked();

        assert!(screens.revision() > before, "the block was not repainted");
        assert!(
            screens.screen("a").is_some(),
            "the screen went away, and the connection would go with it"
        );
        let shown = text(&screens, "a").join("\n");
        assert!(
            !shown.contains("a-secret-from-the-output"),
            "the output stayed on screen with the vault closed: {shown}"
        );
        assert!(
            shown.contains("Vault locked"),
            "it does not say why: {shown}"
        );
    }

    /// The user selects output with the mouse and presses the copy shortcut.
    ///
    /// This is the bug as it was reported: a drag selected nothing and
    /// Ctrl+Shift+C then copied nothing, not even blank text. The gestures
    /// reached no grid, because this screen is not a session and the only
    /// place that was looked in was the session map.
    #[test]
    fn output_can_be_selected_and_copied() {
        let screens = Screens::default();
        screens.open("a", "loja", "Loja");
        screens.output("a", b"hello world", false);

        // The row is found rather than assumed: `open` writes its own notice
        // first, so row 0 is that notice and not the output. Hard-coding 0
        // made this test pass on the notice and prove nothing about output.
        let row = text(&screens, "a")
            .iter()
            .position(|line| line.contains("hello world"))
            .expect("the output is on the screen") as i32;

        screens.pointer(
            "a",
            Pointer::Press {
                col: 0,
                row,
                clicks: 1,
            },
        );
        screens.pointer("a", Pointer::Drag { col: 4, row });
        screens.pointer("a", Pointer::Release);

        assert_eq!(
            screens.pointer("a", Pointer::Copy).as_deref(),
            Some("hello"),
            "the copy shortcut found nothing to copy"
        );
    }

    /// Selecting has to ask for a repaint, or the highlight never appears
    /// and the person cannot see what they are about to copy.
    #[test]
    fn selecting_asks_the_block_to_paint_again() {
        let screens = Screens::default();
        screens.open("a", "loja", "Loja");
        screens.output("a", b"hello world", false);
        let before = screens.revision();
        screens.pointer(
            "a",
            Pointer::Press {
                col: 0,
                row: 0,
                clicks: 1,
            },
        );
        assert!(screens.revision() > before);
    }

    /// A gesture on a screen that does not exist answers nothing and does
    /// not panic: a block can be closed while a drag is still in flight.
    #[test]
    fn a_gesture_on_a_screen_that_is_gone_is_ignored() {
        let screens = Screens::default();
        assert_eq!(screens.pointer("missing", Pointer::Copy), None);
    }
}
