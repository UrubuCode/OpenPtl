//! Ponte entre os callbacks declarados em `ui/main.slint` e a fachada `backend`.
//!
//! A UI só emite intenções; toda regra de negócio vive nos módulos de domínio.
//! Cada callback é registrado uma vez em `run` e usa um handle fraco da janela
//! para evitar o ciclo de referência que vazaria a `AppWindow`.

use std::sync::Arc;

use anyhow::Result;
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};
use zeroize::Zeroizing;

use super::mappers::draft_from_link;
use super::{
    agent_flow, browser_flow, connections_flow, dev_unlock, groups_flow, inactivity_flow,
    keychain_flow, known_hosts_flow, ledger_flow, logs_flow, notes_flow, settings_flow,
    site_logins_flow, sync_flow, update_flow, window_flow, workspace_flow,
};
use super::{AppWindow, ShellStore, VaultRow, VaultState, VaultStore};
use crate::backend::Backend;
use crate::libs::deeplink;
use crate::libs::models::VaultStatus;

use crate::libs::vault::MIN_MASTER_PASSWORD as MIN_PASSWORD_LEN;

pub fn run() -> Result<()> {
    let backend = Arc::new(Backend::new()?);
    let window = AppWindow::new()?;

    apply_vault_status(&window, backend.status()?);
    refresh_vaults(&window, &backend);
    apply_environment(&window, &backend);
    window_flow::bind(&window);
    window_flow::center(&window);
    workspace_flow::bind(&window, Arc::clone(&backend));
    bind_vault(&window, Arc::clone(&backend));
    super::vault_look_flow::bind(&window, Arc::clone(&backend));
    connections_flow::bind(&window, Arc::clone(&backend));
    groups_flow::bind(&window, Arc::clone(&backend));
    // O temporizador de drenagem vive enquanto a janela viver.
    keychain_flow::bind(&window, Arc::clone(&backend));
    known_hosts_flow::bind(&window, Arc::clone(&backend));
    let _logs_refresh = logs_flow::bind(&window, Arc::clone(&backend));
    super::session_flow::bind(&window, Arc::clone(&backend));
    super::connect_flow::bind(&window, Arc::clone(&backend));
    super::files_flow::bind(&window, Arc::clone(&backend));
    super::files_ops::bind(&window, Arc::clone(&backend));
    super::files_perms::bind(&window, Arc::clone(&backend));
    super::editor_flow::bind(&window, Arc::clone(&backend));
    super::external_edit_flow::bind(&window, Arc::clone(&backend));
    settings_flow::bind(&window, Arc::clone(&backend));
    super::shortcuts_flow::bind(&window);
    notes_flow::bind(&window, Arc::clone(&backend));
    site_logins_flow::bind(&window, Arc::clone(&backend));
    super::termius_flow::bind(&window, Arc::clone(&backend));
    super::browser_import_flow::bind(&window, Arc::clone(&backend));
    super::login_groups::bind(&window, Arc::clone(&backend));
    let _browser_check = browser_flow::bind(&window, Arc::clone(&backend));
    let _agent_check = agent_flow::bind(&window, Arc::clone(&backend));
    ledger_flow::bind(&window, Arc::clone(&backend));
    let _sync_refresh = sync_flow::bind(&window, Arc::clone(&backend));
    update_flow::bind(&window, Arc::clone(&backend));
    let _idle_check = inactivity_flow::bind(&window, Arc::clone(&backend));

    try_dev_unlock(&window);

    window.run()?;
    Ok(())
}

/// Lista de cofres e qual está selecionado.
pub fn refresh_vaults(window: &AppWindow, backend: &Backend) {
    let Ok(entries) = backend.vaults() else {
        return;
    };
    let (selected, label) = backend
        .selected_vault()
        .ok()
        .flatten()
        .map(|entry| (entry.id, entry.label))
        .unwrap_or_default();
    let looks = backend.vault_looks().unwrap_or_default();

    let rows: Vec<VaultRow> = entries
        .iter()
        .map(|entry| {
            let (look, path) = looks.get(&entry.id).cloned().unwrap_or_default();
            let picture = path.and_then(|path| Image::load_from_path(&path).ok());
            VaultRow {
                id: entry.id.as_str().into(),
                label: entry.label.as_str().into(),
                initialized: entry.initialized,
                colour: look.colour.into(),
                icon: look.icon.into(),
                has_picture: picture.is_some(),
                picture: picture.unwrap_or_default(),
            }
        })
        .collect();

    let current = rows.iter().find(|row| row.id == selected.as_str());
    let current = current.cloned().unwrap_or_default();
    let store = window.global::<VaultStore>();
    store.set_selected_colour(current.colour);
    store.set_selected_icon(current.icon);
    store.set_selected_has_picture(current.has_picture);
    store.set_selected_picture(current.picture);

    window
        .global::<VaultStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
    window
        .global::<VaultStore>()
        .set_selected(selected.as_str().into());
    window
        .global::<VaultStore>()
        .set_selected_label(label.as_str().into());
    // O Ledger é por cofre: trocar de cofre muda se o botão aparece.
    ledger_flow::refresh(window, backend);
}

/// Aplica a troca de cofre: a tela volta para o formulário de senha, agora
/// apontando para o cofre novo. Nada do cofre anterior sobrevive porque a
/// fachada tranca antes de trocar.
fn adopt_vault(window: &AppWindow, backend: &Backend, outcome: Result<VaultStatus, anyhow::Error>) {
    match outcome {
        Ok(status) => {
            window.global::<VaultStore>().set_error(SharedString::new());
            apply_vault_status(window, status);
            refresh_vaults(window, backend);
        }
        Err(error) => window.global::<VaultStore>().set_error(report(&error)),
    }
}

fn bind_vault(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    let choosing = Arc::clone(&backend);
    window
        .global::<VaultStore>()
        .on_selected_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let outcome = choosing.vault_select(&id);
            adopt_vault(&window, &choosing, outcome);
        });

    let handle = window.as_weak();
    let naming = Arc::clone(&backend);
    window.global::<VaultStore>().on_new_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        match naming.lock() {
            Ok(status) => {
                window.global::<VaultStore>().set_naming(true);
                apply_vault_status(&window, status);
            }
            Err(error) => window.global::<VaultStore>().set_error(report(&error)),
        }
    });

    let handle = window.as_weak();
    let creating = Arc::clone(&backend);
    window.global::<VaultStore>().on_created(move |label| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let outcome = creating.vault_create(&label);
        adopt_vault(&window, &creating, outcome);
    });

    let handle = window.as_weak();
    window
        .global::<VaultStore>()
        .on_submitted(move |password, confirmation| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let initialized = window.global::<VaultStore>().get_state().initialized;

            if let Some(problem) = validate_password(&password, &confirmation, initialized) {
                refuse(&window, problem.into());
                return;
            }

            window.global::<VaultStore>().set_error(SharedString::new());
            window.global::<VaultStore>().set_busy(true);

            open_in_background(&window, Arc::clone(&backend), password, initialized);
        });
}

/// O Argon2id leva meio segundo: roda fora da interface para a janela seguir
/// desenhando o indicador.
fn open_in_background(
    window: &AppWindow,
    backend: Arc<Backend>,
    password: SharedString,
    initialized: bool,
) {
    let handle = window.as_weak();
    let password = Zeroizing::new(password.to_string());
    std::thread::spawn(move || {
        let outcome = if initialized {
            backend.unlock(&password)
        } else {
            backend.initialize(&password)
        };
        // Sem janela não há o que atualizar.
        let _ = handle.upgrade_in_event_loop(move |window| {
            window.global::<VaultStore>().set_busy(false);
            match outcome {
                Ok(status) => after_unlock(&window, &backend, status),
                Err(error) => refuse(&window, report(&error)),
            }
        });
    });
}

/// Senha recusada: a mensagem aparece e o cartão balança.
fn refuse(window: &AppWindow, message: SharedString) {
    let store = window.global::<VaultStore>();
    store.set_error(message);
    store.set_failures(store.get_failures().wrapping_add(1));
}

/// Tudo o que a interface recarrega quando o cofre abre, pela senha ou pelo
/// Ledger.
pub fn after_unlock(window: &AppWindow, backend: &Backend, status: VaultStatus) {
    apply_vault_status(window, status);
    // O próximo trancamento volta para a escolha do cofre.
    window.global::<VaultStore>().set_unlocking(false);
    refresh_vaults(window, backend);
    connections_flow::refresh(window, backend);
    keychain_flow::refresh(window, backend);
    known_hosts_flow::refresh(window, backend);
    settings_flow::refresh(window, backend);
    notes_flow::refresh(window, backend);
    site_logins_flow::refresh(window, backend);
    browser_flow::refresh(window, backend);
    agent_flow::refresh(window, backend);
    sync_flow::refresh_auto_sync(window, backend);
    apply_startup_link(window);
}

/// Uma senha vazia, curta demais ou divergente da confirmação nunca chega ao
/// vault: falhar aqui evita expor a diferença entre senha inválida e incorreta.
fn validate_password(password: &str, confirmation: &str, initialized: bool) -> Option<String> {
    if password.chars().count() < MIN_PASSWORD_LEN {
        return Some(format!(
            "A senha mestre precisa de ao menos {MIN_PASSWORD_LEN} caracteres."
        ));
    }
    if !initialized && password != confirmation {
        return Some("As senhas não coincidem.".to_owned());
    }
    None
}

pub fn apply_vault_status(window: &AppWindow, status: VaultStatus) {
    window.global::<VaultStore>().set_state(VaultState {
        initialized: status.initialized,
        locked: status.locked,
        recoverable: status.recoverable,
    });
}

/// Dados que não mudam durante a execução: versão do binário e onde o cofre
/// guarda seus arquivos.
fn apply_environment(window: &AppWindow, backend: &Backend) {
    window
        .global::<ShellStore>()
        .set_version(env!("CARGO_PKG_VERSION").into());
    if let Ok(path) = backend.storage_path() {
        window.global::<ShellStore>().set_storage_path(path.into());
    }
}

/// Erros do domínio já vêm com contexto e sem segredos; a UI só os formata.
pub fn report(error: &anyhow::Error) -> SharedString {
    format!("{error}").into()
}

/// Um endereço passado na linha de comando — inclusive o que o sistema entrega
/// ao abrir um link `openptl://` — abre o formulário já preenchido. Ele nunca
/// conecta sozinho: um link de terceiros não deve conseguir apontar o
/// aplicativo para um servidor arbitrário sem o usuário ver e confirmar.
fn apply_startup_link(window: &AppWindow) {
    let Some(link) = deeplink::from_arguments(std::env::args()) else {
        return;
    };

    connections_flow::open_form(window, draft_from_link(&link));
}

/// Abre o cofre sozinho quando há senha de desenvolvimento configurada. Em
/// release `dev_unlock::password` devolve sempre `None`, então isto não faz
/// nada — ver `ui/dev_unlock.rs`.
fn try_dev_unlock(window: &AppWindow) {
    let Some(password) = dev_unlock::password() else {
        return;
    };
    window
        .global::<VaultStore>()
        .invoke_submitted(password.as_str().into(), password.as_str().into());
}
