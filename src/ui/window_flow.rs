//! Controls of a window without a system frame.
//!
//! With `no-frame`, dragging, minimizing, maximizing, closing and resizing stop
//! belonging to the window manager and become the application's
//! responsibility. The resize edges live in `ui/layout/resize-edges`.

use std::cell::Cell;
use std::rc::Rc;

use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, LogicalPosition, LogicalSize};

use super::system_move::{self, Handover};
use super::{AppWindow, WindowStore};

/// Below this the title bar and the sidebar no longer fit.
const MIN_WIDTH: f32 = 880.0;
const MIN_HEIGHT: f32 = 560.0;

/// Geometry in logical coordinates.
#[derive(Clone, Copy, Default)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

thread_local! {
    /// Intended geometry while the gesture is happening.
    ///
    /// It is kept here instead of re-read from the window on every event:
    /// `set_size` and `set_position` have no immediate effect, so re-reading
    /// right after returned the old value and the offset was applied twice —
    /// which is what made resizing shake.
    static GESTURE: Cell<Option<Frame>> = const { Cell::new(None) };
}

pub fn bind(window: &AppWindow) {
    bind_move(window);
    bind_resize(window);
    bind_buttons(window);
}

fn bind_move(window: &AppWindow) {
    let handover = Rc::new(Handover::default());

    let handle = window.as_weak();
    let gesture = Rc::clone(&handover);
    window.global::<WindowStore>().on_drag_started(move || {
        gesture.rearm();
        if let Some(window) = handle.upgrade() {
            GESTURE.with(|slot| slot.set(Some(frame_of(&window))));
        }
    });

    // The system's own maximize changes (snap to the top edge, Win+Up) never
    // pass through our buttons.
    let reader = window.as_weak();
    let writer = window.as_weak();
    system_move::watch_maximized(
        move || reader.upgrade().map(|w| w.window().is_maximized()),
        move |maximized| {
            if let Some(window) = writer.upgrade() {
                window.global::<WindowStore>().set_maximized(maximized);
            }
        },
    );

    let handle = window.as_weak();
    window.global::<WindowStore>().on_dragged(move |dx, dy| {
        let Some(window) = handle.upgrade() else {
            return;
        };

        // On Windows the system runs the drag, which brings snapping with it.
        if handover.take(window.window()) {
            return;
        }

        // A maximized window returns to its normal size when dragged, as the
        // system's usual behaviour dictates.
        if window.window().is_maximized() {
            window.window().set_maximized(false);
            window.global::<WindowStore>().set_maximized(false);
            GESTURE.with(|slot| slot.set(Some(frame_of(&window))));
            return;
        }

        let Some(mut frame) = GESTURE.with(|slot| slot.get()) else {
            return;
        };

        frame.x += dx;
        frame.y += dy;
        window
            .window()
            .set_position(LogicalPosition::new(frame.x, frame.y));
        GESTURE.with(|slot| slot.set(Some(frame)));
    });
}

fn bind_resize(window: &AppWindow) {
    let handle = window.as_weak();
    window.global::<WindowStore>().on_resize_started(move || {
        if let Some(window) = handle.upgrade() {
            GESTURE.with(|slot| slot.set(Some(frame_of(&window))));
        }
    });

    let handle = window.as_weak();
    window
        .global::<WindowStore>()
        .on_resized(move |dx, dy, from_left, from_top| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Some(frame) = GESTURE.with(|slot| slot.get()) else {
                return;
            };

            let next = resize(frame, dx, dy, from_left, from_top);

            window
                .window()
                .set_size(LogicalSize::new(next.width, next.height));
            if from_left || from_top {
                window
                    .window()
                    .set_position(LogicalPosition::new(next.x, next.y));
            }
            GESTURE.with(|slot| slot.set(Some(next)));
        });
}

fn bind_buttons(window: &AppWindow) {
    let handle = window.as_weak();
    window.global::<WindowStore>().on_minimize(move || {
        if let Some(window) = handle.upgrade() {
            window.window().set_minimized(true);
        }
    });

    let handle = window.as_weak();
    window.global::<WindowStore>().on_maximize_toggle(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let next = !window.window().is_maximized();
        window.window().set_maximized(next);
        window.global::<WindowStore>().set_maximized(next);
    });

    let handle = window.as_weak();
    window.global::<WindowStore>().on_close(move || {
        if let Some(window) = handle.upgrade() {
            // Unsaved edits in the editor ask first; the answer closes the window.
            if super::editor_flow::guard_quit(&window) {
                return;
            }
            let _ = window.hide();
        }
    });
}

/// The size the window is born with, in `ui/main.slint`.
const BORN: (f64, f64) = (1180.0, 760.0);

/// Centres the window on the main screen. Called once, before it opens.
pub fn center(window: &AppWindow) {
    // The window does not exist yet, and its size reads zero: using it put the
    // corner, not the middle, at the centre of the screen. This first guess
    // keeps it from appearing in one place and jumping to another at the most
    // common resolution.
    let (x, y) = centered((0.0, 0.0), (1920.0, 1080.0), BORN);
    let guess = slint::PhysicalPosition::new(x as i32, y as i32);
    window.window().set_position(guess);

    let handle = window.as_weak();
    let placing = slint::spawn_local(async move {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Ok(native) = window.window().winit_window().await else {
            return;
        };
        let screen = native
            .primary_monitor()
            .or_else(|| native.current_monitor());
        let Some(screen) = screen else {
            return;
        };
        let (at, area, size) = (screen.position(), screen.size(), native.outer_size());
        let (x, y) = centered(
            (f64::from(at.x), f64::from(at.y)),
            (f64::from(area.width), f64::from(area.height)),
            (f64::from(size.width), f64::from(size.height)),
        );
        let place = slint::PhysicalPosition::new(x as i32, y as i32);
        window.window().set_position(place);
    });
    drop(placing);
}

/// Where the window's corner goes. Larger than the screen, it starts at the
/// edge: the title bar has to stay within reach.
fn centered(at: (f64, f64), area: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    let axis = |at: f64, area: f64, size: f64| at + ((area - size) / 2.0).max(0.0);
    (axis(at.0, area.0, size.0), axis(at.1, area.1, size.1))
}

fn frame_of(window: &AppWindow) -> Frame {
    let handle = window.window();
    let scale = handle.scale_factor();
    let position = handle.position();
    let size = handle.size();

    Frame {
        x: position.x as f32 / scale,
        y: position.y as f32 / scale,
        width: size.width as f32 / scale,
        height: size.height as f32 / scale,
    }
}

/// Applies the offset of an edge. Dragging the left or the top shrinks in the
/// opposite direction and moves the window along; the minimum limit is applied
/// before the offset, otherwise the window would keep moving after it stopped
/// shrinking.
fn resize(frame: Frame, dx: f32, dy: f32, from_left: bool, from_top: bool) -> Frame {
    let width = if from_left {
        frame.width - dx
    } else {
        frame.width + dx
    }
    .max(MIN_WIDTH);

    let height = if from_top {
        frame.height - dy
    } else {
        frame.height + dy
    }
    .max(MIN_HEIGHT);

    Frame {
        x: frame.x + if from_left { frame.width - width } else { 0.0 },
        y: frame.y + if from_top { frame.height - height } else { 0.0 },
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_in_the_middle_of_its_screen() {
        assert_eq!(centered((0.0, 0.0), (1920.0, 1080.0), BORN), (370.0, 160.0));
        // Second screen, to the side and lower.
        let second = centered((1920.0, 307.0), (1366.0, 768.0), (1180.0, 760.0));
        assert_eq!(second, (2013.0, 311.0));
        assert_eq!(centered((0.0, 0.0), (800.0, 600.0), BORN), (0.0, 0.0));
    }

    fn frame() -> Frame {
        Frame {
            x: 100.0,
            y: 100.0,
            width: 1000.0,
            height: 700.0,
        }
    }

    #[test]
    fn dragging_the_right_edge_only_changes_the_width() {
        let next = resize(frame(), 50.0, 0.0, false, false);
        assert_eq!(next.width, 1050.0);
        assert_eq!(next.x, 100.0, "the window must not move");
        assert_eq!(next.height, 700.0);
    }

    #[test]
    fn dragging_the_left_edge_moves_and_resizes_together() {
        let next = resize(frame(), 50.0, 0.0, true, false);
        assert_eq!(next.width, 950.0);
        assert_eq!(next.x, 150.0, "the left edge follows the pointer");
    }

    #[test]
    fn the_minimum_stops_the_window_from_sliding() {
        // Shrinking far past the minimum from the left: the width locks and the
        // position has to lock with it.
        let next = resize(frame(), 5000.0, 0.0, true, false);
        assert_eq!(next.width, MIN_WIDTH);
        assert_eq!(next.x, 100.0 + (1000.0 - MIN_WIDTH));

        let further = resize(next, 5000.0, 0.0, true, false);
        assert_eq!(further.width, MIN_WIDTH);
        assert_eq!(further.x, next.x, "at the minimum the window stops moving");
    }

    #[test]
    fn the_top_edge_behaves_like_the_left_one() {
        let next = resize(frame(), 0.0, 40.0, false, true);
        assert_eq!(next.height, 660.0);
        assert_eq!(next.y, 140.0);
        assert_eq!(next.x, 100.0);
    }

    #[test]
    fn the_bottom_edge_never_moves_the_window() {
        let next = resize(frame(), 0.0, -5000.0, false, false);
        assert_eq!(next.height, MIN_HEIGHT);
        assert_eq!(next.y, 100.0);
    }
}
