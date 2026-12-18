//! Trancamento por inatividade.
//!
//! A janela reporta atividade por `ShellStore.activity`; um temporizador
//! consulta a fachada e, se o prazo passou, aplica o cofre trancado na tela.

use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use super::{AppWindow, ShellStore};
use crate::backend::Backend;

/// Folga entre consultas. O prazo mínimo é de um minuto, então 15 s de
/// atraso no pior caso não muda nada para o usuário.
const CHECK_INTERVAL: Duration = Duration::from_secs(15);

pub fn bind(window: &AppWindow, backend: Arc<Backend>) -> Timer {
    let touching = Arc::clone(&backend);
    window
        .global::<ShellStore>()
        .on_activity(move || touching.touch_activity());

    let timer = Timer::default();
    let handle = window.as_weak();
    timer.start(TimerMode::Repeated, CHECK_INTERVAL, move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        if let Some(status) = backend.lock_if_idle() {
            super::bridge::apply_vault_status(&window, status);
        }
        // O mesmo relógio de 15 s serve à sincronização automática: a decisão
        // de rodar ou não fica na fachada.
        backend.auto_sync_tick();
    });
    timer
}
