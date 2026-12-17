//! Token de cancelamento compartilhado entre o cofre e a sincronização.
//!
//! O cofre cancela de forma síncrona, de dentro do `lock()`, enquanto a rodada
//! de sincronização espera de forma assíncrona em `select!`. Daí o par bandeira
//! mais `Notify`: a bandeira responde a quem só quer perguntar, e o `Notify`
//! acorda quem está parado numa chamada de rede.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::Notify;

#[derive(Debug, Default)]
struct Shared {
    cancelled: AtomicBool,
    notify: Notify,
}

/// Cancela um trabalho em voo. Clonar dá outra alça para o mesmo sinal.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    shared: Arc<Shared>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::SeqCst);
        // `notify_waiters` não guarda a notificação para quem ainda não está
        // esperando; a bandeira cobre esse caso, e quem for esperar depois já
        // a encontra ligada.
        self.shared.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.cancelled.load(Ordering::SeqCst)
    }

    /// Volta quando o token é cancelado. Volta na hora se já estiver.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        loop {
            let waiting = self.shared.notify.notified();
            if self.is_cancelled() {
                return;
            }
            waiting.await;
            if self.is_cancelled() {
                return;
            }
        }
    }
}

/// Cancela o token ao ser descartado.
///
/// É o que garante que trancar o cofre, trocar de cofre ou encerrar o
/// aplicativo derrube a rodada em voo, sem depender de alguém lembrar de
/// chamar `cancel`.
#[derive(Debug)]
pub struct CancelOnDrop {
    token: CancelToken,
}

impl CancelOnDrop {
    pub fn new(token: CancelToken) -> Self {
        Self { token }
    }

    pub fn token(&self) -> CancelToken {
        self.token.clone()
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_token_is_not_cancelled() {
        assert!(!CancelToken::new().is_cancelled());
    }

    #[test]
    fn cancelling_is_visible_through_every_clone() {
        let token = CancelToken::new();
        let clone = token.clone();
        token.cancel();
        assert!(clone.is_cancelled());
    }

    #[test]
    fn dropping_the_guard_cancels() {
        let token = CancelToken::new();
        {
            let _guard = CancelOnDrop::new(token.clone());
            assert!(!token.is_cancelled());
        }
        assert!(token.is_cancelled());
    }
}
