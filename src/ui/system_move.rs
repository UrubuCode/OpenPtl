//! Hands a title-bar drag over to the operating system.
//!
//! The windows run with `no-frame`, so nothing enters the system's own move
//! loop, and that loop is what produces Aero Snap, the half-screen preview,
//! Win+arrow follow-ups, edge docking and shake-to-minimize. On Windows the
//! drag is therefore given back: `winit`'s `drag_window` releases the pointer
//! capture and posts `WM_NCLBUTTONDOWN` with `HTCAPTION`. No new dependency
//! and no `unsafe` here; `winit` is already the Slint backend.
//!
//! Everywhere else the application keeps moving the window itself.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

#[cfg(not(target_os = "android"))]
use slint::winit_030::WinitWindowAccessor;
use slint::{Timer, TimerMode};

thread_local! {
    /// Keeps the watchers alive; a `Timer` stops when dropped.
    static WATCHERS: std::cell::RefCell<Vec<Rc<Timer>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Whether this platform lets the system run the title-bar drag.
pub const fn available() -> bool {
    cfg!(windows)
}

/// A drag in progress, so the system is asked once per gesture.
#[derive(Default)]
pub struct Handover(Cell<bool>);

impl Handover {
    /// Called on pointer-down.
    pub fn rearm(&self) {
        self.0.set(false);
    }

    /// Called on every movement of a pressed title bar. Returns `true` when the
    /// system now owns the gesture and the caller must not move the window.
    pub fn take(&self, window: &slint::Window) -> bool {
        if !available() {
            return false;
        }
        if self.0.get() {
            // The system already owns this gesture; Slint keeps reporting
            // movement until it sees the button go up.
            return true;
        }
        if !start(window) {
            return false;
        }
        self.0.set(true);
        true
    }
}

/// There is no title bar to drag on a phone, and no winit to ask.
#[cfg(target_os = "android")]
fn start(_: &slint::Window) -> bool {
    false
}

/// Asks the system to start moving the window. `false` when it could not.
#[cfg(not(target_os = "android"))]
fn start(window: &slint::Window) -> bool {
    let started = window
        .with_winit_window(|native| native.drag_window().is_ok())
        .unwrap_or(false);
    if started {
        // The system captured the pointer, so Slint will never see the button
        // go up and its touch area would stay pressed. Release it far outside
        // any item so no click or double-click is synthesized from it.
        window.dispatch_event(slint::platform::WindowEvent::PointerReleased {
            position: slint::LogicalPosition::new(-1.0e4, -1.0e4),
            button: slint::platform::PointerEventButton::Left,
        });
    }
    started
}

/// Calls `apply(maximized)` whenever the system changes the window's maximized
/// state behind our back: snapping to the top edge, Win+Up, the system menu.
/// `read` returns `None` once the window is gone, which ends the watcher.
pub fn watch_maximized(read: impl Fn() -> Option<bool> + 'static, apply: impl Fn(bool) + 'static) {
    let timer = Rc::new(Timer::default());
    let weak = Rc::downgrade(&timer);
    let last = Cell::new(None::<bool>);
    timer.start(TimerMode::Repeated, Duration::from_millis(200), move || {
        let Some(now) = read() else {
            if let Some(timer) = weak.upgrade() {
                timer.stop();
            }
            return;
        };
        if last.replace(Some(now)) != Some(now) {
            apply(now);
        }
    });
    WATCHERS.with(|all| all.borrow_mut().push(timer));
}
