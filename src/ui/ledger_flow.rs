//! Desbloqueio do cofre por Ledger: tela de abertura e Configurações.
//!
//! O aparelho espera o dono confirmar por até dois minutos, então nada aqui
//! roda no callback: a fachada trabalha fora do event loop e o resultado volta
//! por `upgrade_in_event_loop`.

use std::sync::Arc;

use slint::{ComponentHandle, SharedString};

use super::{bridge, AppWindow, LedgerStore, VaultStore};
use crate::backend::Backend;

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    refresh(window, &backend);
    bind_unlock(window, Arc::clone(&backend));
    bind_enable(window, Arc::clone(&backend));
    bind_disable(window, backend);
}

/// Relê se o cofre selecionado abre pelo Ledger. Chamado sempre que o cofre
/// selecionado muda e depois de ativar ou desativar.
pub fn refresh(window: &AppWindow, backend: &Backend) {
    let availability = backend.ledger_availability();
    let store = window.global::<LedgerStore>();
    store.set_supported(availability.supported);
    store.set_enabled(availability.enabled);
    store.set_address(availability.address.into());
}

fn bind_unlock(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window.global::<LedgerStore>().on_unlock_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        if window.global::<LedgerStore>().get_waiting() {
            return;
        }
        window.global::<VaultStore>().set_error(SharedString::new());
        set_waiting(&window, true);

        let deliver = handle.clone();
        let opened = Arc::clone(&backend);
        backend.ledger_unlock(move |outcome| {
            let _ = deliver.upgrade_in_event_loop(move |window| {
                set_waiting(&window, false);
                match outcome {
                    Ok(status) => bridge::after_unlock(&window, &opened, status),
                    Err(error) => window
                        .global::<VaultStore>()
                        .set_error(format!("{error}").into()),
                }
            });
        });
    });
}

fn bind_enable(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<LedgerStore>()
        .on_enable_requested(move |password| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if window.global::<LedgerStore>().get_waiting() {
                return;
            }
            set_waiting(&window, true);
            window.global::<LedgerStore>().set_message(
                "Confirme no Ledger, duas vezes: a segunda confere a primeira.".into(),
            );

            let deliver = handle.clone();
            let enabled = Arc::clone(&backend);
            backend.ledger_enable(password.to_string(), move |outcome| {
                let _ = deliver.upgrade_in_event_loop(move |window| {
                    set_waiting(&window, false);
                    let message = match outcome {
                        Ok(_) => "Ledger ativado. A senha mestre continua valendo.".to_owned(),
                        Err(error) => format!("{error}"),
                    };
                    window.global::<LedgerStore>().set_message(message.into());
                    refresh(&window, &enabled);
                });
            });
        });
}

fn bind_disable(window: &AppWindow, backend: Arc<Backend>) {
    let handle = window.as_weak();
    window
        .global::<LedgerStore>()
        .on_disable_requested(move || {
            let deliver = handle.clone();
            let disabled = Arc::clone(&backend);
            backend.ledger_disable(move |outcome| {
                let _ = deliver.upgrade_in_event_loop(move |window| {
                    let message = match outcome {
                        Ok(()) => {
                            "Ledger desativado. O cofre abre só com a senha mestre.".to_owned()
                        }
                        Err(error) => format!("{error}"),
                    };
                    window.global::<LedgerStore>().set_message(message.into());
                    refresh(&window, &disabled);
                });
            });
        });
}

/// A espera pelo aparelho também desabilita o formulário de senha: abrir pelos
/// dois caminhos ao mesmo tempo só confundiria o resultado.
fn set_waiting(window: &AppWindow, waiting: bool) {
    window.global::<LedgerStore>().set_waiting(waiting);
    window.global::<VaultStore>().set_busy(waiting);
}
