//! Fluxo das sessões SSH: conectar, confirmar host, teclado e tamanho.
//!
//! Escreve só no `SessionStore`. A regra do produto está aqui, visível: host
//! desconhecido NÃO conecta — a interface mostra a impressão digital e espera a
//! confirmação, e só então a chave vai para o cofre e a conexão é tentada de
//! novo.

use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{AppWindow, HostChallenge, SessionRow, SessionStore};
use crate::backend::sessions::ConnectOutcome;
use crate::backend::Backend;
use crate::libs::known_hosts::TrustedHost;

/// O host que está esperando confirmação, e qual perfil o pediu.
///
/// Guardado em Rust e não no global: a chave apresentada não é dado de
/// apresentação, e a interface só precisa da impressão digital.
#[derive(Default)]
struct PendingHost {
    profile_id: String,
    host: Option<TrustedHost>,
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let pending: Arc<Mutex<PendingHost>> = Arc::new(Mutex::new(PendingHost::default()));

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_connect_requested(move |profile_id| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<SessionStore>();
            store.set_status_message("Conectando...".into());

            match facade.session_open(&profile_id) {
                ConnectOutcome::Connected { id } => {
                    if let Ok(mut pending) = slot.lock() {
                        *pending = PendingHost::default();
                    }
                    store.set_active(id.into());
                    store.set_status_message(SharedString::new());
                    refresh_rows(&window, &facade);
                }
                ConnectOutcome::NeedsHostConfirmation {
                    host,
                    port,
                    key_type,
                    fingerprint,
                    known_fingerprint,
                    changed,
                    presented,
                } => {
                    if let Ok(mut pending) = slot.lock() {
                        pending.profile_id = profile_id.to_string();
                        pending.host = Some(presented);
                    }

                    // Chave trocada e host novo nao podem parecer a mesma coisa.
                    let aviso = if changed {
                        format!(
                            "A chave deste servidor MUDOU. Antes: {}. Pode ser troca legitima \
                             do servidor, pode ser alguem no meio do caminho.",
                            known_fingerprint.as_deref().unwrap_or("desconhecida")
                        )
                    } else {
                        "Servidor ainda nao confirmado neste cofre.".to_string()
                    };

                    store.set_challenge(HostChallenge {
                        active: true,
                        id: profile_id.clone(),
                        host: host.into(),
                        port: port.to_string().into(),
                        key_type: key_type.into(),
                        fingerprint: fingerprint.into(),
                        known_hosts_path: SharedString::new(),
                    });
                    store.set_status_message(aviso.into());
                }
                ConnectOutcome::Refused(reason) => {
                    store.set_status_message(reason.into());
                }
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_challenge_accepted(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<SessionStore>();

            let (profile_id, host) = match slot.lock() {
                Ok(mut pending) => (pending.profile_id.clone(), pending.host.take()),
                Err(_) => return,
            };
            let Some(host) = host else {
                return;
            };

            store.set_challenge(HostChallenge::default());

            if let Err(error) = facade.trust_host(&host) {
                store.set_status_message(format!("Falha ao gravar o host: {}", error).into());
                return;
            }

            // Grava e tenta de novo: agora a chave esta no cofre e o
            // verificador a reconhece.
            store.invoke_connect_requested(profile_id.into());
        });

    let handle = window.as_weak();
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_challenge_rejected(move || {
            if let Ok(mut pending) = slot.lock() {
                *pending = PendingHost::default();
            }
            if let Some(window) = handle.upgrade() {
                let store = window.global::<SessionStore>();
                store.set_challenge(HostChallenge::default());
                store.set_status_message("Conexao cancelada pelo usuario.".into());
            }
        });

    let facade = Arc::clone(&backend);
    window
        .global::<SessionStore>()
        .on_terminal_input_sent(move |id, _ctrl, _alt| {
            facade.session_send(&id, id.as_bytes().to_vec());
        });

    let facade = Arc::clone(&backend);
    window.global::<SessionStore>().on_terminal_resized(
        move |id, width, height, cell_w, cell_h| {
            let cols = if cell_w > 0.0 {
                (width / cell_w) as u32
            } else {
                80
            };
            let rows = if cell_h > 0.0 {
                (height / cell_h) as u32
            } else {
                24
            };
            facade.session_resize(&id, cols.max(1), rows.max(1));
        },
    );

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<SessionStore>().on_closed(move |id| {
        facade.session_close(&id);
        if let Some(window) = handle.upgrade() {
            refresh_rows(&window, &facade);
        }
    });

    window.global::<SessionStore>().on_selected(move |id| {
        let _ = id;
    });

    refresh_rows(window, &backend);
}

fn refresh_rows(window: &AppWindow, backend: &Backend) {
    let rows: Vec<SessionRow> = backend
        .session_rows()
        .into_iter()
        .map(|(id, profile_id, label, connected_at)| SessionRow {
            id: id.into(),
            profile_id: profile_id.into(),
            kind: "ssh".into(),
            label: label.into(),
            connected_at: connected_at.into(),
        })
        .collect();

    window
        .global::<SessionStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
}
