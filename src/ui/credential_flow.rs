//! The credential question: the key file chosen and the password typed go
//! from the window to the backend, and nowhere else.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, SharedString};

use super::{AppWindow, ApplicationsStore};
use crate::backend::{Backend, TypedCredential};

/// The path stays on this side: the window only shows it.
pub type Chosen = Rc<RefCell<Option<PathBuf>>>;

pub fn bind(window: &AppWindow, backend: &Arc<Backend>) -> Chosen {
    let chosen = Chosen::default();
    let store = window.global::<ApplicationsStore>();

    let (handle, file) = (window.as_weak(), Rc::clone(&chosen));
    store.on_key_file_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Some(path) = super::files_ops::pick_file() else {
            return;
        };
        let store = window.global::<ApplicationsStore>();
        store.set_credential_file(path.display().to_string().into());
        store.set_credential_error(SharedString::new());
        *file.borrow_mut() = Some(path);
    });

    let (handle, file) = (window.as_weak(), Rc::clone(&chosen));
    store.on_key_file_cleared(move || {
        if let Some(window) = handle.upgrade() {
            clear(&window, &file);
        }
    });

    let (handle, file) = (window.as_weak(), Rc::clone(&chosen));
    let facade = Arc::clone(backend);
    store.on_credential_given(move |id, password, passphrase| {
        let (Some(window), Ok(id)) = (handle.upgrade(), u64::try_from(id)) else {
            return;
        };
        let typed = TypedCredential {
            key_file: file.borrow().clone(),
            password: password.as_str().into(),
            passphrase: passphrase.as_str().into(),
        };
        if let Err(error) = facade.agent_credential(id, typed) {
            let store = window.global::<ApplicationsStore>();
            store.set_credential_error(error.into());
        }
    });

    chosen
}

pub fn clear(window: &AppWindow, chosen: &Chosen) {
    chosen.borrow_mut().take();
    let store = window.global::<ApplicationsStore>();
    store.set_credential_file(SharedString::new());
    store.set_credential_error(SharedString::new());
}
