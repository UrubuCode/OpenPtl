//! Sincronização automática do cofre aberto.
//!
//! A interface chama `auto_sync_tick` num temporizador; a decisão de quando
//! rodar mora aqui. Rodar de novo é seguro: os lotes são imutáveis e a
//! convergência sai do relógio lógico, não de quantas vezes a rodada passou.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Backend;

/// Intervalo entre rodadas com o cofre aberto e uma conta conectada.
const AUTO_SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// Espera depois de uma rodada que falhou: o mesmo erro de permissão a cada
/// minuto só encheria o diário.
const AUTO_SYNC_BACKOFF: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct Schedule {
    /// O cofre estava aberto na consulta anterior. A transição para aberto
    /// dispara uma rodada na hora.
    was_open: bool,
    last_run: Option<Instant>,
}

#[derive(Default)]
pub(super) struct AutoSync(Mutex<Schedule>);

impl Backend {
    /// Consulta periódica da interface. Roda uma sincronização quando:
    /// o cofre acabou de abrir, ou passou o intervalo desde a última — e há
    /// conta conectada e nenhuma rodada em andamento.
    pub fn auto_sync_tick(&self) {
        let open = self
            .status()
            .map(|status| status.initialized && !status.locked)
            .unwrap_or(false);
        let Ok(mut schedule) = self.auto_sync.0.lock() else {
            return;
        };
        let just_opened = open && !schedule.was_open;
        schedule.was_open = open;
        if !open
            || !self.auto_sync_enabled()
            || self.sync_user().is_none()
            || super::sync::sync_running()
        {
            return;
        }

        let failed = self
            .sync_reporter()
            .state()
            .is_some_and(|state| state.status == "error");
        let wait = if failed {
            AUTO_SYNC_BACKOFF
        } else {
            AUTO_SYNC_INTERVAL
        };
        let due = schedule.last_run.is_none_or(|last| last.elapsed() >= wait);
        if !just_opened && !due {
            return;
        }

        schedule.last_run = Some(Instant::now());
        drop(schedule);
        self.journal().info("Sincronização automática");
        self.sync_now();
    }
}

impl Backend {
    /// A sincronização automática está ligada no cofre aberto. Trancado ou
    /// ilegível, conta como ligada: é o padrão.
    pub fn auto_sync_enabled(&self) -> bool {
        self.vault()
            .and_then(|vault| vault.auto_sync_enabled())
            .unwrap_or(true)
    }

    pub fn set_auto_sync(&self, enabled: bool) -> anyhow::Result<()> {
        self.vault()?.set_auto_sync(enabled)
    }

    /// Linha de estado do painel: rodando, última vez que deu certo ou nada.
    pub fn sync_status_line(&self) -> String {
        if super::sync::sync_running() {
            return "Sincronizando…".to_owned();
        }
        super::sync::last_sync_ok()
            .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
            .map(|at| {
                let local = at.with_timezone(&chrono::Local);
                format!("Última sincronização às {}", local.format("%H:%M"))
            })
            .unwrap_or_default()
    }
}
