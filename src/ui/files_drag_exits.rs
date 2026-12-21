//! Every way a file drag can end leaves the store clear.
//!
//! The bug these hold down: after one drag the next press did nothing. The
//! row's hold timer was bound to `touch.pressed` and the row's own assignments
//! replaced that binding on first use, so the row could never hold again; and
//! nothing but a release over the row put `FileDragStore.active` back down, so
//! a row destroyed under the pointer left a drag armed for good.

use slint::ComponentHandle;

use super::{files_state, AppWindow, FileDragStore};

fn armed() -> AppWindow {
    i_slint_backend_testing::init_no_event_loop();
    let window = AppWindow::new().expect("window");
    let store = window.global::<FileDragStore>();
    store.set_active(true);
    store.set_outside(true);
    store.set_over_session("s1".into());
    store.set_over_folder("/srv".into());
    store.set_over_folder_session("s1".into());
    store.set_verdict("Move to srv".into());
    store.set_verdict_kind(2);
    window
}

fn assert_clear(window: &AppWindow) {
    let store = window.global::<FileDragStore>();
    assert!(!store.get_active(), "still armed");
    assert!(store.get_over_session().is_empty());
    assert!(store.get_over_folder().is_empty());
    assert!(store.get_over_folder_session().is_empty());
    assert!(store.get_verdict().is_empty());
    assert_eq!(store.get_verdict_kind(), 0);
}

#[test]
fn cancel_clears_every_field_of_the_gesture() {
    let window = armed();
    super::files_drag::cancel(&window);
    assert_clear(&window);
}

#[test]
fn republishing_the_rows_cancels_a_drag_in_progress() {
    let window = armed();
    files_state::publish(&window);
    assert_clear(&window);
}

#[test]
fn closing_the_session_cancels_a_drag_in_progress() {
    let window = armed();
    files_state::forget(&window, "s1");
    assert_clear(&window);
}

#[test]
fn a_new_drag_can_start_after_any_exit() {
    let window = armed();
    super::files_drag::cancel(&window);
    let store = window.global::<FileDragStore>();
    store.set_active(true);
    assert!(store.get_active());
}

/// The Slint side cannot be driven from here, so its wiring is read.
#[test]
fn the_slint_exits_all_go_through_cancel() {
    let panes = include_str!("../../ui/components/block-panes.slint");
    assert!(!panes.contains("FileDragStore.active = false"));
    assert_eq!(panes.matches("FileDragStore.cancel()").count(), 2);

    let line = include_str!("../../ui/components/file-line.slint");
    assert!(
        !line.contains("running: touch.pressed;"),
        "a bound timer is replaced by the first assignment and the row stops holding"
    );
    assert!(line.contains("hold.running = root.left-down"));
    assert!(line.contains("drag-cancelled(root.data)"));
}
