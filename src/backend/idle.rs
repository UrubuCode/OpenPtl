//! Relógio de inatividade do cofre aberto.
//!
//! A interface avisa cada movimento ou tecla; o temporizador da UI pergunta se
//! o prazo configurado passou e, se passou, tranca. O relógio fica aqui, e não
//! na UI, para que a regra de quando trancar seja do domínio.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Backend;

pub(super) struct IdleClock(Mutex<Instant>);

impl IdleClock {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Instant::now()))
    }

    pub(super) fn touch(&self) {
        if let Ok(mut last) = self.0.lock() {
            *last = Instant::now();
        }
    }
}

impl Backend {
    /// Registra atividade do usuário. Barato: chamado a cada movimento.
    pub fn touch_activity(&self) {
        self.idle.touch();
    }

    /// Tranca o cofre se ele está aberto e o prazo de inatividade passou.
    ///
    /// Devolve o novo estado só quando trancou. O prazo vem das
    /// configurações do próprio cofre (`inactivity_lock_minutes`).
    pub fn lock_if_idle(&self) -> Option<crate::libs::models::VaultStatus> {
        let status = self.status().ok()?;
        if status.locked || !status.initialized {
            self.touch_activity();
            return None;
        }
        let minutes = self.settings().ok()?.inactivity_lock_minutes;
        let idle = self.idle.0.lock().ok()?.elapsed();
        if idle < Duration::from_secs(u64::from(minutes) * 60) {
            return None;
        }
        self.lock().ok()
    }
}
