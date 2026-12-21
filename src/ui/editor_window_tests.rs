//! The editor has a window of its own, and each window has its own globals.
//!
//! The plan assumed it from how `theme_flow` writes `Theme` into `BlockWindow`;
//! these run it against the compiled interface instead of trusting the reading.

use slint::ComponentHandle;

use super::editor_host::{self, Ask};
use super::{AppWindow, EditorStore, EditorWindow, Theme};

fn windows() -> (AppWindow, EditorWindow) {
    i_slint_backend_testing::init_no_event_loop();
    (
        AppWindow::new().expect("main window"),
        EditorWindow::new().expect("editor window"),
    )
}

#[test]
fn a_third_window_type_has_its_own_editor_store() {
    let (main, editor) = windows();
    main.global::<EditorStore>().set_path("/etc/a".into());
    editor.global::<EditorStore>().set_path("/etc/b".into());
    assert_eq!(main.global::<EditorStore>().get_path(), "/etc/a");
    assert_eq!(editor.global::<EditorStore>().get_path(), "/etc/b");

    editor.global::<Theme>().set_preference("light".into());
    assert_ne!(
        main.global::<Theme>().get_preference(),
        editor.global::<Theme>().get_preference()
    );
}

#[test]
fn the_document_is_written_to_whichever_window_hosts_it() {
    let (main, editor) = windows();

    // As a block: the main window's store.
    editor_host::update(&main, |view| view.path = "/etc/nginx.conf".to_string());
    assert_eq!(main.global::<EditorStore>().get_path(), "/etc/nginx.conf");
    assert!(!main.global::<EditorStore>().get_windowed());

    // Moved to the window: the same state is pushed into the window's store.
    editor_host::replace_window(Some(editor.clone_strong()));
    editor_host::push(&main);
    assert_eq!(editor.global::<EditorStore>().get_path(), "/etc/nginx.conf");
    assert!(editor.global::<EditorStore>().get_windowed());

    // The question goes with it, and clears with it.
    editor_host::set_ask(&main, Ask::Window);
    assert!(!editor.global::<EditorStore>().get_close_block().is_empty());
    assert_eq!(editor_host::take_ask(&main), Ask::Window);
    assert!(editor.global::<EditorStore>().get_close_block().is_empty());

    editor_host::clear(&main);
    assert!(editor.global::<EditorStore>().get_path().is_empty());
    editor_host::replace_window(None);
    assert!(!editor_host::windowed());
}
