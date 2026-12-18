//! Conexões SSH da IA. São só dela: não vê nem usa os terminais do usuário.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::libs::cancel::CancelToken;
use crate::libs::models::{AgentMode, ConnectionProfile};
use crate::libs::ssh::SshSession;

pub(super) const MAX_CONNECTIONS: usize = 4;

/// O que interrompe uma espera: a desistência da IA, o corte do acesso ou o
/// trancamento do cofre. O que não se aplica fica num sinal que nunca dispara.
#[derive(Default)]
pub(super) struct Stop {
    pub call: CancelToken,
    pub access: CancelToken,
    pub vault: CancelToken,
}

impl Stop {
    pub(super) async fn wait(&self) {
        tokio::select! {
            () = self.call.cancelled() => {}
            () = self.access.cancelled() => {}
            () = self.vault.cancelled() => {}
        }
    }

    pub(super) fn is_set(&self) -> bool {
        [&self.call, &self.access, &self.vault]
            .iter()
            .any(|signal| signal.is_cancelled())
    }
}

pub(super) struct Connection {
    /// Como estava ao conectar. Sem credencial.
    pub profile: ConnectionProfile,
    pub session: SshSession,
    /// A ponte que a abriu; outra não a usa.
    pub client: u64,
    /// O modo que o usuário viu ao confirmar.
    pub mode: AgentMode,
    /// O usuário respondeu "permitir tudo".
    pub free: AtomicBool,
    pub cut: CancelToken,
    /// Um comando por vez.
    pub busy: tokio::sync::Mutex<()>,
}

impl Connection {
    pub(super) fn is_free(&self) -> bool {
        self.free.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub(super) struct Connections {
    open: Arc<Mutex<HashMap<String, Arc<Connection>>>>,
    /// Vagas pedidas e ainda não abertas, para o limite valer para as duas.
    opening: Arc<Mutex<usize>>,
}

/// Vaga reservada enquanto se conecta.
pub(super) struct Reserved(Arc<Mutex<usize>>);

impl Drop for Reserved {
    fn drop(&mut self) {
        *lock(&self.0) -= 1;
    }
}

impl Connections {
    pub(super) fn reserve(&self) -> Option<Reserved> {
        let mut opening = lock(&self.opening);
        if *opening + lock(&self.open).len() >= MAX_CONNECTIONS {
            return None;
        }
        *opening += 1;
        Some(Reserved(Arc::clone(&self.opening)))
    }

    /// Guarda e passa a vigiar: qualquer um dos sinais fecha a conexão, sem
    /// depender de um novo pedido. `closed` roda ao fechar.
    pub(super) fn keep(
        &self,
        id: String,
        connection: Connection,
        until: Stop,
        closed: impl FnOnce() + Send + 'static,
    ) {
        let connection = Arc::new(connection);
        lock(&self.open).insert(id.clone(), Arc::clone(&connection));
        let open = Arc::clone(&self.open);
        tokio::spawn(async move {
            tokio::select! {
                () = until.wait() => {}
                () = connection.cut.cancelled() => {}
                () = dropped(&connection.session) => {}
            }
            connection.cut.cancel();
            lock(&open).remove(&id);
            // Deixa o comando em curso mandar o pedido de encerrar.
            drop(connection.busy.lock().await);
            closed();
            connection.session.disconnect().await;
        });
    }

    pub(super) fn cut(&self, id: &str) {
        if let Some(connection) = lock(&self.open).get(id) {
            connection.cut.cancel();
        }
    }

    pub(super) fn get(&self, id: &str, client: u64) -> Option<Arc<Connection>> {
        let found = lock(&self.open).get(id).cloned();
        found.filter(|connection| connection.client == client && !connection.cut.is_cancelled())
    }

    /// Corta as que satisfazem a condição e devolve quantas foram.
    pub(super) fn cut_where(&self, chosen: impl Fn(&Connection) -> bool) -> usize {
        let open = lock(&self.open);
        let mut total = 0;
        for connection in open.values().filter(|connection| chosen(connection)) {
            connection.cut.cancel();
            total += 1;
        }
        total
    }

    pub(super) fn names(&self) -> Vec<String> {
        let open = lock(&self.open);
        let alive = open.values().filter(|item| !item.cut.is_cancelled());
        let mut names: Vec<_> = alive.map(|item| item.profile.name.clone()).collect();
        names.sort();
        names
    }
}

/// Espera a conexão cair sozinha: servidor reiniciado ou rede perdida.
async fn dropped(session: &SshSession) {
    while !session.is_closed() {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(|broken| broken.into_inner())
}
