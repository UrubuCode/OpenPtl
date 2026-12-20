//! "Customize vault": name, picture, colour and icon of the vault in use.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};

use super::bridge::{refresh_vaults, report};
use super::{AppWindow, VaultStore};
use crate::backend::Backend;
use crate::lang;
use crate::libs::vault_looks::{self, ImageChange};

/// The chosen picture only goes to disk on "Save".
type Pending = Rc<RefCell<ImageChange>>;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let pending: Pending = Rc::new(RefCell::new(ImageChange::Keep));
    bind_open(window, Arc::clone(&backend), Rc::clone(&pending));
    bind_picture(window, Rc::clone(&pending));
    bind_save(window, backend, pending);
}

fn bind_open(window: &AppWindow, backend: Arc<Backend>, pending: Pending) {
    let handle = window.as_weak();
    window.global::<VaultStore>().on_look_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<VaultStore>();
        let id = store.get_selected();
        let looks = backend.vault_looks().unwrap_or_default();
        let (look, path) = looks.get(id.as_str()).cloned().unwrap_or_default();
        let picture = path.and_then(|path| Image::load_from_path(&path).ok());

        *pending.borrow_mut() = ImageChange::Keep;
        store.set_edit_name(store.get_selected_label());
        store.set_edit_colour(or_default(&look.colour, "azul"));
        store.set_edit_icon(or_default(&look.icon, "security"));
        store.set_edit_has_picture(picture.is_some());
        store.set_edit_picture(picture.unwrap_or_default());
        store.set_look_error(SharedString::new());
        store.set_look_open(true);
    });
}

fn bind_picture(window: &AppWindow, pending: Pending) {
    let handle = window.as_weak();
    let choosing = Rc::clone(&pending);
    window.global::<VaultStore>().on_picture_requested(move || {
        let chosen = rfd::FileDialog::new()
            .add_filter(lang::tr("Image"), &["png", "jpg", "jpeg"])
            .pick_file();
        let (Some(window), Some(path)) = (handle.upgrade(), chosen) else {
            return;
        };
        adopt_picture(&window, &choosing, &path);
    });

    let handle = window.as_weak();
    window.global::<VaultStore>().on_picture_removed(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        *pending.borrow_mut() = ImageChange::Remove;
        window.global::<VaultStore>().set_edit_has_picture(false);
    });
}

fn adopt_picture(window: &AppWindow, pending: &Pending, path: &Path) {
    let store = window.global::<VaultStore>();
    match vault_looks::badge(path) {
        Ok(pixels) => {
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
                pixels.as_raw(),
                pixels.width(),
                pixels.height(),
            );
            store.set_edit_picture(Image::from_rgba8(buffer));
            store.set_edit_has_picture(true);
            store.set_look_error(SharedString::new());
            *pending.borrow_mut() = ImageChange::Set(pixels);
        }
        Err(error) => store.set_look_error(report(&error)),
    }
}

fn bind_save(window: &AppWindow, backend: Arc<Backend>, pending: Pending) {
    let handle = window.as_weak();
    window.global::<VaultStore>().on_look_saved(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<VaultStore>();
        let id = store.get_selected();
        let change = std::mem::replace(&mut *pending.borrow_mut(), ImageChange::Keep);
        let outcome = backend
            .vault_rename(&id, &store.get_edit_name())
            .and_then(|_| {
                let colour = store.get_edit_colour();
                backend.vault_set_look(&id, &colour, &store.get_edit_icon(), change)
            });
        match outcome {
            Ok(()) => {
                store.set_look_open(false);
                refresh_vaults(&window, &backend);
            }
            Err(error) => store.set_look_error(report(&error)),
        }
    });
}

fn or_default(chosen: &str, default: &str) -> SharedString {
    if chosen.is_empty() { default } else { chosen }.into()
}
