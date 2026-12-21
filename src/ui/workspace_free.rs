//! The free format: dragging, resizing and rolling up floating blocks.
//!
//! The geometry lives here and not in the interface: the UI sends offsets and
//! receives positions already contained within the limits, which keeps the
//! containment rule in one place. Every handler is a no-op on a grid block,
//! which has no `Free` geometry to change.

use slint::ComponentHandle;

use super::workspace_flow::{active_tab_mut, STATE};
use super::workspace_model::{Free, MIN_HEIGHT, MIN_WIDTH};
use super::workspace_rows::update_rows;
use super::{AppWindow, WorkspaceStore};

pub fn bind(window: &AppWindow) {
    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_moved(move |id, dx, dy| {
            let canvas = canvas_size();
            with_free(&handle, &id, |free| {
                free.x += dx;
                free.y += dy;
                // Moving leaves full mode: the block no longer fills the
                // canvas, and keeping the flag would leave the button offering
                // "restore" for a block that is already restored.
                free.restore = None;
                contain(free, canvas);
            });
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_resized(move |id, dx, dy| {
            let canvas = canvas_size();
            with_free(&handle, &id, |free| {
                free.width = (free.width + dx).max(MIN_WIDTH);
                free.height = (free.height + dy).max(MIN_HEIGHT);
                free.restore = None;
                contain(free, canvas);
            });
        });

    let handle = window.as_weak();
    window
        .global::<WorkspaceStore>()
        .on_block_minimize_toggled(move |id| {
            with_free(&handle, &id, |free| free.minimized = !free.minimized);
        });
}

/// Changes the geometry of a free block and updates only the matching rows.
///
/// Swapping the whole model on every event destroyed and recreated the
/// `BlockFrame`s, and with them the `TouchArea` that was driving the gesture --
/// which is what made dragging and resizing a block practically impossible.
fn with_free(handle: &slint::Weak<AppWindow>, id: &str, apply: impl FnOnce(&mut Free)) {
    let Some(window) = handle.upgrade() else {
        return;
    };
    let changed = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let free = active_tab_mut(&mut state)
            .and_then(|tab| tab.blocks.iter_mut().find(|block| block.id == id))
            .and_then(|block| block.free.as_mut());
        match free {
            Some(free) => {
                apply(free);
                true
            }
            None => false,
        }
    });
    if changed {
        update_rows(&window);
    }
}

fn canvas_size() -> (f32, f32) {
    STATE.with(|state| state.borrow().canvas)
}

/// Keeps the block inside the canvas.
///
/// The size is adjusted before the position: a block larger than the area has
/// to shrink, otherwise pushing it inside would only hide the other end. A
/// canvas not yet measured leaves the block alone.
pub(super) fn contain(free: &mut Free, canvas: (f32, f32)) {
    let (width, height) = canvas;
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    free.width = free.width.min(width).max(MIN_WIDTH);
    free.height = free.height.min(height).max(MIN_HEIGHT);
    free.x = free.x.clamp(0.0, (width - free.width).max(0.0));
    free.y = free.y.clamp(0.0, (height - free.height).max(0.0));
}
