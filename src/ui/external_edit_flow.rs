//! Abrir um arquivo remoto num editor instalado na máquina.
//!
//! Separado de `editor_flow.rs`, que é o editor embutido: aqui o arquivo sai
//! do produto, e o que volta é um aviso de que ele mudou.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, VecModel};

use super::{AppWindow, FileStore, SelectOption, SessionStore};
use crate::backend::Backend;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    publish(window, &backend);

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileStore>()
        .on_open_with_requested(move |path, editor_id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            open_with(&window, &facade, &path, &editor_id);
        });
}

/// Publica os editores encontrados.
///
/// Uma vez, na abertura: procurar no `PATH` a cada vez que o menu abre
/// custaria uma varredura de disco por clique, e ninguém instala um editor
/// com o aplicativo aberto esperando que ele apareça no mesmo instante.
fn publish(window: &AppWindow, backend: &Backend) {
    let options: Vec<SelectOption> = backend
        .external_editors()
        .into_iter()
        .map(|editor| SelectOption {
            id: editor.id.into(),
            label: editor.label.into(),
        })
        .collect();

    window
        .global::<FileStore>()
        .set_editors(ModelRc::new(VecModel::from(options)));
}

pub(super) fn open_with(window: &AppWindow, backend: &Arc<Backend>, path: &str, editor_id: &str) {
    let session = window.global::<SessionStore>().get_active().to_string();
    let store = window.global::<FileStore>();

    let Some(editor) = backend
        .external_editors()
        .into_iter()
        .find(|editor| editor.id == editor_id)
    else {
        store.set_message("Esse editor nao esta mais instalado.".into());
        return;
    };

    match backend.edit_externally(&session, path, &editor) {
        Ok(reports) => {
            store.set_message(
                format!(
                    "Aberto no {}. Salvar la reenvia para o servidor.",
                    editor.label
                )
                .into(),
            );

            // O vigia fala por um canal; trazer a fala para o laço de eventos
            // é o que permite dizer "enviado de volta" sem o usuário
            // perguntar.
            let handle = window.as_weak();
            std::thread::spawn(move || {
                while let Ok(message) = reports.recv() {
                    let handle = handle.clone();
                    let _ = handle.upgrade_in_event_loop(move |window| {
                        window.global::<FileStore>().set_message(message.into());
                    });
                }
            });
        }
        Err(error) => store.set_message(format!("{error}").into()),
    }
}
