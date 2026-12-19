//! Fluxo do chaveiro: listar, criar, editar e excluir entradas.
//!
//! Segredos só saem do cofre para preencher o formulário de edição; a lista
//! carrega apenas nome, tipo e data.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::connections_flow::grid_rows;
use super::{AppWindow, KeychainDraft, KeychainGridRow, KeychainRow, KeychainStore, SelectOption};
use crate::backend::Backend;
use crate::libs::models::{KeychainEntry, KeychainEntryType, SecretString};
use crate::libs::ssh::certificate::is_certificate;
use crate::libs::ssh::keygen::KeyAlgorithm;

const KIND_PASSWORD: &str = "password";
const KIND_SSH_KEY: &str = "ssh_key";
const KIND_SECRET: &str = "secret";

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<KeychainStore>()
        .on_create_requested(move || {
            if let Some(window) = handle.upgrade() {
                open_form(&window, empty_draft());
            }
        });

    let handle = window.as_weak();
    let editing = Arc::clone(&backend);
    window
        .global::<KeychainStore>()
        .on_edit_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match editing.keychain_entry(&id) {
                Ok(entry) => open_form(&window, to_draft(&entry)),
                Err(error) => window
                    .global::<KeychainStore>()
                    .set_error(format!("{error}").into()),
            }
        });

    let handle = window.as_weak();
    let deleting = Arc::clone(&backend);
    window
        .global::<KeychainStore>()
        .on_delete_requested(move |id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            match deleting.keychain_delete(&id) {
                Ok(()) => refresh(&window, &deleting),
                Err(error) => window
                    .global::<KeychainStore>()
                    .set_error(format!("{error}").into()),
            }
        });

    let handle = window.as_weak();
    window.global::<KeychainStore>().on_form_dismissed(move || {
        if let Some(window) = handle.upgrade() {
            close_form(&window);
        }
    });

    let handle = window.as_weak();
    let saving = Arc::clone(&backend);
    let listing = Arc::clone(&backend);
    window.global::<KeychainStore>().on_saved(move |draft| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        match saving.keychain_save(from_draft(&draft)) {
            Ok(_) => {
                close_form(&window);
                refresh(&window, &listing);
            }
            Err(error) => window
                .global::<KeychainStore>()
                .set_error(format!("{error}").into()),
        }
    });

    // Gera o par e preenche o rascunho ABERTO, sem salvar: o usuario ainda
    // revisa o nome e decide. A chave nao passa por arquivo nem pela area de
    // transferencia a caminho do cofre.
    let handle = window.as_weak();
    let generator = Arc::clone(&backend);
    window.global::<KeychainStore>().on_key_generate_requested(
        move |algorithm, name, passphrase| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<KeychainStore>();
            // Dois cliques enquanto a primeira chave sai dariam duas chaves,
            // e a segunda sobrescreveria a primeira sem aviso.
            if store.get_generating() {
                return;
            }

            let Some(algorithm) = KeyAlgorithm::from_label(&algorithm) else {
                store.set_error("Algoritmo de chave desconhecido".into());
                return;
            };

            // O comentario identifica a chave no `authorized_keys` do servidor;
            // sem nome, um rotulo generico e melhor que vazio.
            let comment = if name.trim().is_empty() {
                "openptl".to_string()
            } else {
                name.trim().to_string()
            };

            store.set_error(SharedString::new());
            store.set_generating(true);

            // Fora da thread da interface: RSA 4096 leva segundos, e feito
            // aqui dentro congelava a janela inteira. A resposta volta pelo
            // laco de eventos, que e a unica forma de tocar nos globais.
            let deliver = handle.clone();
            generator.keychain_generate_key(
                algorithm,
                comment,
                passphrase.to_string(),
                move |outcome| {
                    let _ = deliver.upgrade_in_event_loop(move |window| {
                        let store = window.global::<KeychainStore>();
                        store.set_generating(false);
                        match outcome {
                            Ok(key) => {
                                let mut draft = store.get_draft();
                                draft.private_key = key.private_key.expose().into();
                                draft.public_key = key.public_key.clone().into();
                                draft.kind = KIND_SSH_KEY.into();
                                store.set_draft(draft);
                                store.set_generated(store.get_generated() + 1);
                                store.set_error(
                                    format!("Par gerado. Impressao digital: {}", key.fingerprint)
                                        .into(),
                                );
                            }
                            Err(error) => store.set_error(format!("{error}").into()),
                        }
                    });
                },
            );
        },
    );

    // Senha e segredo seguem o mesmo caminho do par de chaves: nascem aqui,
    // com a fonte de aleatoriedade do sistema, e caem direto no rascunho
    // aberto. Nenhum dos dois e salvo ate o usuario clicar em Salvar.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<KeychainStore>()
        .on_password_generate_requested(move || {
            if let Some(window) = handle.upgrade() {
                let store = window.global::<KeychainStore>();
                let mut draft = store.get_draft();
                draft.password = facade.generate_password().expose().into();
                draft.kind = "password".into();
                store.set_draft(draft);
                store.set_generated(store.get_generated() + 1);
                store.set_error(SharedString::new());
            }
        });

    let handle = window.as_weak();
    window
        .global::<KeychainStore>()
        .on_secret_generate_requested(move || {
            if let Some(window) = handle.upgrade() {
                let store = window.global::<KeychainStore>();
                let mut draft = store.get_draft();
                // O segredo mora no mesmo campo da senha: para o cofre os
                // dois sao um valor protegido, e o que os separa e o `kind`.
                draft.password = backend.generate_secret().expose().into();
                draft.kind = "secret".into();
                store.set_draft(draft);
                store.set_generated(store.get_generated() + 1);
                store.set_error(SharedString::new());
            }
        });
}

pub fn refresh(window: &AppWindow, backend: &Backend) {
    match backend.keychain() {
        Ok(entries) => {
            let rows = entries.iter().map(to_row).collect::<Vec<_>>();
            let store = window.global::<KeychainStore>();
            let grid = grid_rows(rows.clone(), |cells| KeychainGridRow { cells });
            store.set_grid(ModelRc::new(VecModel::from(grid)));
            store.set_rows(ModelRc::new(VecModel::from(rows)));

            // A mesma lista alimenta a escolha de chave no formulario de
            // conexao, para o usuario escolher pelo nome em vez de digitar um
            // identificador.
            let options = entries
                .iter()
                .map(|entry| SelectOption {
                    id: entry.id.as_str().into(),
                    label: entry.name.as_str().into(),
                })
                .collect::<Vec<_>>();
            window
                .global::<KeychainStore>()
                .set_options(ModelRc::new(VecModel::from(options)));
        }
        Err(error) => window
            .global::<KeychainStore>()
            .set_error(format!("{error}").into()),
    }
}

fn open_form(window: &AppWindow, draft: KeychainDraft) {
    window.global::<KeychainStore>().set_draft(draft);
    window
        .global::<KeychainStore>()
        .set_error(SharedString::new());
    window.global::<KeychainStore>().set_form_open(true);
}

fn close_form(window: &AppWindow) {
    window.global::<KeychainStore>().set_form_open(false);
    window.global::<KeychainStore>().set_draft(empty_draft());
    window
        .global::<KeychainStore>()
        .set_error(SharedString::new());
}

fn to_row(entry: &KeychainEntry) -> KeychainRow {
    KeychainRow {
        id: entry.id.as_str().into(),
        name: entry.name.as_str().into(),
        kind: label_of(entry).into(),
        family: kind_of(&entry.entry_type).into(),
        created_at: format_timestamp(entry.created_at).into(),
    }
}

fn to_draft(entry: &KeychainEntry) -> KeychainDraft {
    KeychainDraft {
        id: entry.id.as_str().into(),
        name: entry.name.as_str().into(),
        kind: kind_of(&entry.entry_type).into(),
        password: entry
            .password
            .as_ref()
            .map(|v| v.expose())
            .unwrap_or_default()
            .into(),
        private_key: entry
            .private_key
            .as_ref()
            .map(|v| v.expose())
            .unwrap_or_default()
            .into(),
        public_key: entry.public_key.clone().unwrap_or_default().into(),
        passphrase: entry.passphrase.clone().unwrap_or_default().into(),
    }
}

fn empty_draft() -> KeychainDraft {
    KeychainDraft {
        kind: KIND_PASSWORD.into(),
        ..Default::default()
    }
}

fn from_draft(draft: &KeychainDraft) -> KeychainEntry {
    let entry_type = match draft.kind.as_str() {
        KIND_SSH_KEY => KeychainEntryType::SshKey,
        KIND_SECRET => KeychainEntryType::Secret,
        _ => KeychainEntryType::Password,
    };

    KeychainEntry {
        id: draft.id.to_string(),
        name: draft.name.trim().to_string(),
        entry_type,
        password: optional(&draft.password).map(SecretString::from),
        private_key: optional(&draft.private_key).map(SecretString::from),
        public_key: optional(&draft.public_key),
        passphrase: optional(&draft.passphrase),
        created_at: 0,
    }
}

fn kind_of(entry_type: &KeychainEntryType) -> &'static str {
    match entry_type {
        KeychainEntryType::Password => KIND_PASSWORD,
        KeychainEntryType::SshKey => KIND_SSH_KEY,
        KeychainEntryType::Secret => KIND_SECRET,
    }
}

fn label_of(entry: &KeychainEntry) -> &'static str {
    let public = entry.public_key.as_deref().unwrap_or_default();
    match entry.entry_type {
        KeychainEntryType::SshKey if is_certificate(public) => "Chave SSH com certificado",
        KeychainEntryType::Password => "Senha",
        KeychainEntryType::SshKey => "Chave SSH",
        KeychainEntryType::Secret => "Segredo",
    }
}

/// Data de criação em formato local legível; zero significa "sem registro".
fn format_timestamp(seconds: i64) -> String {
    if seconds <= 0 {
        return String::new();
    }
    Utc.timestamp_opt(seconds, 0)
        .single()
        .map(|moment| moment.format("%d/%m/%Y").to_string())
        .unwrap_or_default()
}

fn optional(value: &SharedString) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}
