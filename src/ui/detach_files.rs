//! O explorador remoto dentro de uma janela destacada.
//!
//! A janela tem a própria lista, e não o `FileStore` do painel: globais não
//! atravessam janela no Slint, e mesmo que atravessassem, as duas podem estar
//! em pastas diferentes — um estado só faria uma arrastar a outra.

use std::path::PathBuf;
use std::sync::Arc;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::{AppWindow, BlockWindow, FileStore, TransferRow};
use crate::backend::Backend;

pub fn bind(window: &BlockWindow, main: &AppWindow, backend: Arc<Backend>, session_id: &str) {
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_path_requested(move |path| {
        if let Some(window) = handle.upgrade() {
            list(&window, &facade, &id, &path);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_parent_requested(move || {
        if let Some(window) = handle.upgrade() {
            let parent = Backend::sftp_parent(window.get_path().as_ref());
            list(&window, &facade, &id, &parent);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_reload_requested(move || {
        if let Some(window) = handle.upgrade() {
            let current = window.get_path().to_string();
            list(&window, &facade, &id, &current);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_folder_created(move |name| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let dir = window.get_path().to_string();
        match facade.sftp_mkdir(&id, &dir, &name) {
            Ok(_) => list(&window, &facade, &id, &dir),
            Err(error) => window.set_message(format!("{error}").into()),
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_delete_requested(move |path, is_dir| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let dir = window.get_path().to_string();
        match facade.sftp_remove(&id, &path, is_dir) {
            Ok(()) => list(&window, &facade, &id, &dir),
            Err(error) => window.set_message(format!("{error}").into()),
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_download_requested(move |path| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Some(into) = super::files_ops::pick_folder() else {
            return;
        };
        let name = super::files_ops::last_segment(&path);
        let row = queue(&window, &name, "baixando");
        let facade = Arc::clone(&facade);
        let id = id.clone();
        let path = path.to_string();
        let handle = window.as_weak();
        std::thread::spawn(move || {
            let outcome = facade
                .sftp_download(&id, &path, &into)
                .map(|target| target.display().to_string());
            settle(handle, row, outcome);
        });
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_upload_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Some(local) = super::files_ops::pick_file() else {
            return;
        };
        let dir = window.get_path().to_string();
        let name = local
            .file_name()
            .map(|part| part.to_string_lossy().to_string())
            .unwrap_or_default();
        let row = queue(&window, &name, "enviando");
        let facade = Arc::clone(&facade);
        let id = id.clone();
        let local: PathBuf = local;
        let handle = window.as_weak();
        std::thread::spawn(move || {
            let outcome = facade.sftp_upload(&id, &local, &dir);
            settle(handle, row, outcome);
        });
    });

    let handle = window.as_weak();
    window.on_transfers_cleared(move || {
        if let Some(window) = handle.upgrade() {
            window.set_transfers(ModelRc::new(VecModel::from(Vec::<TransferRow>::new())));
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_rename_requested(move |from, to| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let dir = window.get_path().to_string();
        match facade.sftp_rename(&id, &from, &to) {
            Ok(_) => list(&window, &facade, &id, &dir),
            Err(error) => window.set_message(format!("{error}").into()),
        }
    });

    let handle = window.as_weak();
    window.on_permissions_requested(move |path, bits, is_dir| {
        if let Some(window) = handle.upgrade() {
            window.set_permissions_target(path);
            window.set_permissions_bits(bits);
            window.set_permissions_is_dir(is_dir);
            window.set_permissions_open(true);
        }
    });

    let handle = window.as_weak();
    window.on_permissions_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            window.set_permissions_open(false);
        }
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let id = session_id.to_string();
    window.on_chmod_requested(move |path, mode| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let dir = window.get_path().to_string();
        window.set_permissions_open(false);
        // Preserva setuid, setgid e sticky, que nao estao nas nove chaves.
        let kept = window.get_permissions_bits().max(0) as u32 & 0o7000;
        match facade.sftp_chmod(&id, &path, (mode.max(0) as u32 & 0o777) | kept) {
            Ok(()) => list(&window, &facade, &id, &dir),
            Err(error) => window.set_message(format!("{error}").into()),
        }
    });

    window.on_copy_path_requested(|path| super::clipboard::copy(&path));

    // Abrir no editor volta para a janela principal: o editor rasteriza numa
    // imagem que vive no `FileStore` dela, e globais nao atravessam janela.
    // Dois editores, um por janela, seriam dois estados do mesmo arquivo.
    let editing = main.as_weak();
    window.on_edit_requested(move |path| {
        if let Some(main) = editing.upgrade() {
            main.global::<FileStore>()
                .invoke_editor_open_requested(path);
        }
    });
}

/// Põe a transferência na fila e devolve o id dela.
fn queue(window: &BlockWindow, name: &str, direction: &str) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let mut rows: Vec<TransferRow> = window.get_transfers().iter().collect();
    rows.push(TransferRow {
        id: id.clone().into(),
        name: name.into(),
        direction: direction.into(),
        progress: 0,
        detail: "em andamento".into(),
        failed: false,
        done: false,
    });
    window.set_transfers(ModelRc::new(VecModel::from(rows)));
    id
}

/// Fecha a linha da fila, de volta no laço de eventos.
fn settle(handle: slint::Weak<BlockWindow>, id: String, outcome: anyhow::Result<String>) {
    let _ = handle.upgrade_in_event_loop(move |window| {
        let (detail, failed) = match outcome {
            Ok(target) => (target, false),
            Err(error) => (format!("{error}"), true),
        };

        let rows: Vec<TransferRow> = window
            .get_transfers()
            .iter()
            .map(|mut row| {
                if row.id == id.as_str() {
                    row.progress = 100;
                    row.detail = detail.clone().into();
                    row.failed = failed;
                    row.done = true;
                }
                row
            })
            .collect();
        window.set_transfers(ModelRc::new(VecModel::from(rows)));
    });
}

/// Lê um diretório remoto e publica as linhas nesta janela.
pub(super) fn list(window: &BlockWindow, backend: &Backend, session_id: &str, path: &str) {
    match super::files_flow::listing(backend, session_id, path) {
        Ok(found) => {
            window.set_path(found.path.into());
            window.set_rows(ModelRc::new(VecModel::from(found.rows)));
            window.set_message(SharedString::new());
        }
        Err(error) => window.set_message(format!("{error}").into()),
    }
}
