//! Rename, move, permissions and copy path, in the panel.
//!
//! Separate from `files_ops.rs` because that one handles transfers, which leave
//! the event loop, and this is a short request per click.

use std::sync::Arc;

use slint::ComponentHandle;

use super::{AppWindow, FileStore, SessionStore};
use crate::backend::Backend;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_rename_requested(move |from, to| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<FileStore>();
            let session = window.global::<SessionStore>().get_active().to_string();
            match facade.sftp_rename(&session, &from, &to) {
                Ok(_) => super::files_flow::reload(&window, &facade),
                Err(error) => store.set_message(format!("{error}").into()),
            }
        });

    // Opening the dialog is just storing the target: whoever knows the current
    // bits is whoever just listed, and that is where they come from.
    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_permissions_requested(move |path, bits, is_dir| {
            if let Some(window) = handle.upgrade() {
                let store = window.global::<FileStore>();
                store.set_permissions_target(path);
                store.set_permissions_bits(bits);
                store.set_permissions_is_dir(is_dir);
                store.set_permissions_open(true);
            }
        });

    let handle = window.as_weak();
    window
        .global::<FileStore>()
        .on_permissions_dismissed(move || {
            if let Some(window) = handle.upgrade() {
                window.global::<FileStore>().set_permissions_open(false);
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_chmod_requested(move |path, mode| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<FileStore>();
            let session = window.global::<SessionStore>().get_active().to_string();
            store.set_permissions_open(false);
            // The top three bits — setuid, setgid and sticky — do not appear
            // among the nine switches and are preserved. Without this,
            // touching the permissions of `/tmp` turned it from 1777 into 0777,
            // and a shared folder lost the setgid that makes it work.
            let kept = store.get_permissions_bits().max(0) as u32 & 0o7000;
            match facade.sftp_chmod(&session, &path, (mode.max(0) as u32 & 0o777) | kept) {
                Ok(()) => super::files_flow::reload(&window, &facade),
                Err(error) => store.set_message(format!("{error}").into()),
            }
        });

    window
        .global::<FileStore>()
        .on_copy_path_requested(|path| super::clipboard::copy(&path));
}
