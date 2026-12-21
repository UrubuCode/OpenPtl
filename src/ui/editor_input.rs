//! What the person does to the open file: keys, the mouse, the wheel, the
//! clipboard.
//!
//! The editor itself (`libs/editor`) never touches the clipboard or the
//! server; the reads and writes that need them happen here, so a failed
//! clipboard write can be seen and acted on.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Weak};

use super::clipboard;
use super::editor_flow::{draw, save, set_last_size, with_editor};
use super::{AppWindow, FileStore};
use crate::backend::{Backend, EDITOR_MAX_BYTES};
use crate::lang;
use crate::libs::editor::{to_command, Command, Refused};

thread_local! {
    /// A paint is already queued for the next frame.
    static DRAW_QUEUED: Cell<bool> = const { Cell::new(false) };
}

/// One frame at 60 Hz. A drag or a wheel sends events far faster than the screen
/// refreshes, and each paint rasterizes the whole area.
const FRAME: Duration = Duration::from_millis(16);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_resized(move |width, height, scale| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let (width, height) = (width.max(1) as u32, height.max(1) as u32);
            set_last_size(width, height, scale);
            with_editor(|editor| editor.resize(width, height, scale));
            draw(&window);
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_key_pressed(move |text, ctrl, alt, shift| {
            let Some(window) = handle.upgrade() else {
                return false;
            };
            // A key that is not in the editor's table is not accepted: it goes
            // on to the application's shortcuts.
            let Some(command) = to_command(&text, ctrl, alt, shift) else {
                return false;
            };
            run(&window, &backend, command);
            true
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_pointer(move |action, x, y, mods| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let now = Instant::now();
            let shift = mods & 1 != 0;
            match action.as_str() {
                "press" => {
                    with_editor(|editor| editor.press(x, y, shift, now));
                    draw(&window);
                }
                "drag" => {
                    with_editor(|editor| editor.drag(x, y));
                    schedule_draw(&handle);
                }
                "release" => {
                    with_editor(|editor| editor.release());
                }
                _ => {}
            }
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_editor_scrolled(move |delta| {
            with_editor(|editor| editor.scroll(delta));
            schedule_draw(&handle);
        });
}

fn run(window: &AppWindow, backend: &Arc<Backend>, command: Command) {
    let now = Instant::now();
    match command {
        Command::Save => save(window, backend, false),
        Command::Copy => copy(window),
        Command::Cut => cut(window, now),
        Command::Paste => paste(window, now),
        other => {
            with_editor(|editor| editor.run(other, now));
        }
    }
    draw(window);
}

fn message(window: &AppWindow, text: String) {
    window.global::<FileStore>().set_editor_message(text.into());
}

fn copy(window: &AppWindow) {
    let Some(text) = with_editor(|editor| editor.selected_text()).flatten() else {
        return;
    };
    if clipboard::try_copy(&text).is_err() {
        message(
            window,
            lang::tr("Could not copy: the clipboard is in use by another program."),
        );
    }
}

/// Cut deletes only after the clipboard really took the text. A silent failure
/// here would destroy text that never reached anywhere.
fn cut(window: &AppWindow, now: Instant) {
    let Some(text) = with_editor(|editor| editor.selected_text()).flatten() else {
        return;
    };
    if clipboard::try_copy(&text).is_err() {
        message(
            window,
            lang::tr(
                "Could not copy: the clipboard is in use by another program. Nothing was cut.",
            ),
        );
        return;
    }
    with_editor(|editor| editor.delete_selection(now));
}

fn paste(window: &AppWindow, now: Instant) {
    let Some(text) = clipboard::read_text() else {
        message(window, lang::tr("The clipboard has no text."));
        return;
    };
    let result = with_editor(|editor| editor.paste(&text, EDITOR_MAX_BYTES as usize, now));
    if let Some(Err(Refused::TooLarge)) = result {
        message(
            window,
            lang::tr("Pasting that would make the file larger than the editor can open (2 MiB)."),
        );
    }
}

/// Paints on the next frame, once, however many events arrive until then.
fn schedule_draw(handle: &Weak<AppWindow>) {
    if DRAW_QUEUED.with(|queued| queued.replace(true)) {
        return;
    }
    let handle = handle.clone();
    slint::Timer::single_shot(FRAME, move || {
        DRAW_QUEUED.with(|queued| queued.set(false));
        if let Some(window) = handle.upgrade() {
            draw(&window);
        }
    });
}
