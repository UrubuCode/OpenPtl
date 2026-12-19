//! Renomear, mover, permissões e copiar caminho, no painel.
//!
//! Separado de `files_ops.rs` porque aquele cuida de transferência, que sai do
//! laço de eventos, e isto é um pedido curto por clique.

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

    // Abrir o diálogo é só guardar o alvo: quem sabe os bits atuais é quem
    // acabou de listar, e é de lá que eles vêm.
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
            // Os tres bits de cima — setuid, setgid e sticky — nao aparecem
            // nas nove chaves e sao preservados. Sem isto, mexer nas
            // permissoes de `/tmp` o transformava de 1777 em 0777, e uma
            // pasta compartilhada perdia o setgid que a faz funcionar.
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
