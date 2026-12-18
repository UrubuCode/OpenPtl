//! Operações de sincronização expostas à interface.
//!
//! Uma rodada é sempre: baixar o que falta, aplicar localmente, enviar a fila
//! e, se o log tiver crescido demais, compactar. O cofre só é tocado na thread
//! que faz a chamada, nunca dentro da tarefa assíncrona, para não segurar o
//! cadeado durante a rede.

/// Repositório privado sugerido para o cofre.
const GITHUB_NEW_REPOSITORY_URL: &str =
    "https://github.com/new?name=openptl-vault&visibility=private";
/// Onde o usuário digita o código do fluxo de dispositivo.
const GITHUB_DEVICE_URL: &str = "https://github.com/login/device";

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};

use super::Backend;
use crate::constants::REMOTE_COMPACTION_THRESHOLD;
use crate::libs::cancel::CancelToken;
use crate::libs::journal::Journal;
use crate::libs::models::{AuthServer, SyncDestination, SyncLoggedUser, SyncTarget};
use crate::libs::models::{BackendMessage, SyncState};
use crate::libs::sync::{fetch_official_servers, Reporter, SyncManager};
use crate::libs::vault::SyncSession;

/// Uma rodada por vez. Um pedido durante uma rodada liga `SYNC_RERUN` em vez
/// de criar outra tarefa com contexto que pode envelhecer.
static SYNC_RUNNING: AtomicBool = AtomicBool::new(false);
/// Quando a última rodada terminou sem erro, em segundos Unix; zero, nunca.
static LAST_SYNC_OK: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static SYNC_RERUN: AtomicBool = AtomicBool::new(false);

impl Backend {
    pub fn sync_reporter(&self) -> Reporter {
        self.sync_reporter.clone()
    }

    /// Conta conectada no destino que o cofre aberto usa.
    pub fn sync_user(&self) -> Option<SyncLoggedUser> {
        crate::libs::sync::logged_user_at(self.sync_target().destination)
    }

    /// Destino de sincronização do cofre aberto. Trancado ou sem escolha
    /// gravada, vale o Drive.
    pub fn sync_target(&self) -> SyncTarget {
        self.vault()
            .and_then(|vault| vault.sync_target())
            .unwrap_or_default()
    }

    /// Escolhe o destino do cofre aberto: Drive ou GitHub e, no GitHub, qual
    /// repositório quando a instalação libera mais de um.
    pub fn set_sync_target(&self, target: SyncTarget) -> Result<()> {
        self.vault()?.set_sync_target(target)
    }

    /// Página de instalação do aplicativo do GitHub no repositório do cofre.
    /// `None` enquanto o aplicativo não tiver sido registrado.
    pub fn github_install_url(&self) -> Option<&'static str> {
        crate::libs::sync::github_install_url()
    }

    /// Abre no navegador uma página do GitHub ligada à sincronização.
    ///
    /// `kind` é `new-repository` (criar o repositório privado), `install`
    /// (instalar o app nele) ou `device` (confirmar o código do login). Só
    /// endereços do próprio GitHub saem daqui.
    pub fn open_github_page(&self, kind: &str) -> Result<()> {
        let url = match kind {
            "new-repository" => GITHUB_NEW_REPOSITORY_URL.to_owned(),
            "install" => self
                .github_install_url()
                .ok_or_else(|| anyhow!("O app do GitHub ainda não foi registrado"))?
                .to_owned(),
            "device" => self
                .sync_reporter
                .state()
                .and_then(|state| state.verification_url)
                .filter(|url| url.starts_with("https://github.com/"))
                .unwrap_or_else(|| GITHUB_DEVICE_URL.to_owned()),
            other => return Err(anyhow!("Página do GitHub desconhecida: {other}")),
        };
        crate::libs::sync::open_login_url(&url)
    }

    /// Busca a lista oficial de servidores, mescla com a local e abre o
    /// navegador no servidor escolhido.
    ///
    /// A consulta acontece a cada login para que uma troca de endereço ou de
    /// `client_id` chegue sem exigir atualização do aplicativo. Falhar nela
    /// não impede o login: seguimos com o que o cofre já conhece.
    ///
    /// No GitHub não há servidor intermediário: o login é o fluxo de
    /// dispositivo, e o código a confirmar chega à interface pelo `reporter`.
    pub fn sync_login(&self) {
        if self.sync_target().destination == SyncDestination::GitHub {
            return self.github_login();
        }

        let sync = Arc::clone(&self.sync);
        let vault = Arc::clone(&self.vault);
        let reporter = self.sync_reporter.clone();
        // Token novo a cada login: um cancelamento anterior nao pode derrubar
        // o login seguinte antes de ele comecar.
        let login_cancel = self.reset_login_cancel();
        let journal = self.journal();
        journal.info("Login no Google Drive iniciado");

        self.runtime.spawn(async move {
            if let Ok(servers) = fetch_official_servers().await {
                if let Ok(mut vault) = vault.lock() {
                    let _ = vault.merge_remote_servers(servers);
                }
            }

            let selected = {
                let Ok(vault) = vault.lock() else {
                    return;
                };
                vault.selected_auth_server().ok()
            };
            let Some(server) = selected else {
                report_failure(
                    &reporter,
                    &journal,
                    Some(anyhow!("Nenhum servidor de autenticação escolhido")),
                );
                return;
            };

            let outcome = sync
                .lock()
                .await
                .google_login(
                    &login_cancel,
                    &reporter,
                    &server.address,
                    server.client_id.clone(),
                )
                .await;
            report_failure(&reporter, &journal, outcome.err());
        });
    }

    fn github_login(&self) {
        let sync = Arc::clone(&self.sync);
        let reporter = self.sync_reporter.clone();
        let login_cancel = self.reset_login_cancel();
        let journal = self.journal();
        journal.info("Login no GitHub iniciado");

        self.runtime.spawn(async move {
            let outcome = sync
                .lock()
                .await
                .github_login(&login_cancel, &reporter)
                .await;
            report_failure(&reporter, &journal, outcome.err());
        });
    }

    /// Rodada completa: recebe, aplica, envia e compacta.
    ///
    /// Single-flight: uma rodada por vez, e um pedido que chegue durante uma
    /// rodada agenda a próxima em vez de enfileirar outra tarefa. Enfileirar
    /// era o que deixava uma rodada antiga, com o contexto de outro cofre,
    /// acordar depois da troca.
    pub fn sync_now(&self) {
        self.journal().info("Sincronização iniciada");
        if SYNC_RUNNING.swap(true, Ordering::SeqCst) {
            SYNC_RERUN.store(true, Ordering::SeqCst);
            return;
        }

        // Só o Drive passa pelo servidor de auth; o GitHub renova sozinho.
        let target = self.sync_target();
        let servers = match target.destination {
            SyncDestination::Drive => self.sync_servers(),
            SyncDestination::GitHub => Ok((String::new(), Vec::new())),
        };
        let Ok((address, fallbacks)) = servers else {
            SYNC_RUNNING.store(false, Ordering::SeqCst);
            return;
        };
        let route = Route {
            target,
            address,
            fallbacks,
        };
        // A sessão prova posse deste cofre destrancado. Toda volta ao cofre
        // durante a rodada é conferida contra ela.
        let Ok(session) = self.begin_sync() else {
            SYNC_RUNNING.store(false, Ordering::SeqCst);
            return;
        };

        let sync = Arc::clone(&self.sync);
        let vault = Arc::clone(&self.vault);
        let reporter = self.sync_reporter.clone();
        let journal = self.journal();

        self.runtime.spawn(async move {
            let mut session = session;
            loop {
                let outcome =
                    run_round(&sync, &vault, &reporter, &journal, session, route.clone()).await;
                if let Err(error) = outcome {
                    report_failure(&reporter, &journal, Some(error));
                } else {
                    reporter.clear_progress();
                    LAST_SYNC_OK.store(chrono::Local::now().timestamp(), Ordering::SeqCst);
                    journal.info("Sincronização concluída");
                }

                // O pedido feito DURANTE a rodada precisa rodar agora. Antes a
                // bandeira era apagada e descartada: o clique do usuário no meio
                // de uma sincronia simplesmente não acontecia.
                if !SYNC_RERUN.swap(false, Ordering::SeqCst) {
                    break;
                }

                // Sessão nova: a anterior foi consumida, e o cofre pode ter sido
                // trancado ou trocado enquanto a rodada corria. O destino é
                // relido junto: se o cofre de agora usa outro, esta tarefa
                // para, em vez de levar um cofre ao destino do anterior.
                let next = vault.lock().ok().and_then(|vault| {
                    let target = vault.sync_target().ok()?;
                    Some((vault.begin_sync().ok()?, target))
                });
                match next {
                    Some((value, target)) if target == route.target => session = value,
                    _ => break,
                }
            }
            SYNC_RUNNING.store(false, Ordering::SeqCst);
        });
    }

    /// Mantidos como atalhos da interface: ambos disparam a rodada completa,
    /// porque com log de mutações enviar sem receber deixaria o aparelho
    /// publicando sobre um estado que ele nem conhece.
    pub fn sync_push(&self) {
        self.sync_now();
    }

    pub fn sync_pull(&self) {
        self.sync_now();
    }

    /// Token de login novo, cancelando o anterior se ainda estiver vivo.
    ///
    /// Guardado no `Backend` porque o login segura o mutex do `SyncManager`
    /// ate o navegador responder: cancelar por dentro dele travaria.
    fn reset_login_cancel(&self) -> CancelToken {
        let fresh = CancelToken::new();
        if let Ok(mut slot) = self.login_cancel.lock() {
            slot.cancel();
            *slot = fresh.clone();
        }
        fresh
    }

    /// Cancela a rodada em voo. A barra de progresso NAO e limpa aqui: quem
    /// limpa e o fim da rodada, senao a interface soltaria os botoes com a
    /// rodada ainda rodando.
    pub fn sync_cancel(&self) {
        if let Ok(mut vault) = self.vault.lock() {
            vault.cancel_sync();
        }
        if let Ok(slot) = self.login_cancel.lock() {
            slot.cancel();
        }
        self.sync_reporter
            .status(crate::libs::sync::cancelled_sync_state());
    }

    /// Sai da conta do destino em uso. A sessão do outro destino fica: outro
    /// cofre pode depender dela.
    pub fn sync_logout(&self) {
        crate::libs::sync::clear_local_auth_at(self.sync_target().destination);
        self.sync_reporter.clear_progress();
    }

    /// Atualiza a lista de servidores a partir do repositório oficial.
    pub fn refresh_auth_servers<F>(&self, on_done: F)
    where
        F: FnOnce(Result<Vec<AuthServer>>) + Send + 'static,
    {
        let vault = Arc::clone(&self.vault);
        self.runtime.spawn(async move {
            let fetched = fetch_official_servers().await;
            let outcome = match fetched {
                Ok(servers) => {
                    let mut guard = match vault.lock() {
                        Ok(guard) => guard,
                        Err(_) => return on_done(Err(anyhow!("vault_indisponivel"))),
                    };
                    guard
                        .merge_remote_servers(servers)
                        .and_then(|()| guard.auth_servers_list())
                }
                Err(error) => Err(error),
            };
            on_done(outcome);
        });
    }

    /// Endereço do servidor de auth escolhido, mais os demais como reserva.
    fn sync_servers(&self) -> Result<(String, Vec<String>)> {
        let vault = self.vault()?;
        let selected = vault.selected_auth_server()?;
        let fallbacks = vault
            .auth_servers_list()?
            .into_iter()
            .map(|server| server.address)
            .filter(|address| *address != selected.address)
            .collect();
        Ok((selected.address, fallbacks))
    }

    /// Abre a sessao que prova posse do cofre destrancado nesta rodada.
    fn begin_sync(&self) -> Result<SyncSession> {
        self.vault()?.begin_sync()
    }
}

/// Fecha uma etapa que falhou: registra no diário e mostra o erro.
///
/// O erro vai como estado, não como progresso. Como progresso, a interface
/// achava que a etapa seguia rodando e deixava os botões travados.
fn report_failure(reporter: &Reporter, journal: &Journal, error: Option<anyhow::Error>) {
    reporter.clear_progress();
    let Some(error) = error else {
        return;
    };
    let text = format!("{error}");
    journal.error(format!("Sincronização: {text}"));
    reporter.status(SyncState {
        connected: false,
        status: "error".to_string(),
        message: BackendMessage::from(text),
        last_sync_at: None,
        pending_user_code: None,
        verification_url: None,
    });
}

/// Por onde a rodada passa: o destino do cofre e, no Drive, os servidores de
/// auth que renovam o token.
#[derive(Clone)]
struct Route {
    target: SyncTarget,
    address: String,
    fallbacks: Vec<String>,
}

/// Uma rodada, do começo ao fim.
///
/// Extraída de `sync_now` para que todo passo possa usar `?`: a versão
/// anterior descartava o resultado de `mark_files_seen`, `confirm_pushed` e
/// `adopt_compaction` com `let _`, e a rodada terminava "com sucesso" mesmo
/// quando o diário não tinha sido gravado.
async fn run_round(
    sync: &tokio::sync::Mutex<SyncManager>,
    vault: &std::sync::Mutex<crate::libs::vault::VaultManager>,
    reporter: &Reporter,
    journal: &crate::libs::journal::Journal,
    session: SyncSession,
    route: Route,
) -> Result<()> {
    let mut manager = sync.lock().await;
    manager.use_target(route.target);
    manager.use_servers(route.address, route.fallbacks);

    let cursor = with_vault(vault, |vault| vault.sync_cursor(&session))?;

    let fetched = manager
        .fetch_remote(
            reporter,
            &session.key,
            &session.vault_id,
            &session.cancel,
            &cursor.seen,
        )
        .await?;

    // Aplicar antes de enviar: o que chegou pode alterar o que a fila local
    // ainda vai publicar. Tudo numa seção só, sob o cadeado, sem `await`.
    let pending = with_vault(vault, |vault| {
        vault.ingest_remote(&session, &fetched.batches, fetched.snapshots)?;
        vault.quarantine_files(&session, &fetched.unreadable)?;
        vault.pending_batches(&session)
    })?;

    // Lacuna nao bloqueia: o CRDT e comutativo e o que chegou fora de ordem ja
    // foi aplicado. Mas o usuario precisa saber que o destino deixou de entregar
    // alteracoes de algum aparelho -- em silencio, isso parece convergencia.
    let gaps = with_vault(vault, |vault| vault.sync_gaps(&session))?;
    for (device, missing_from) in gaps {
        journal.warning(format!(
            "O destino remoto nao entregou a alteracao {} do aparelho {}",
            missing_from, device
        ));
    }

    if !pending.is_empty() {
        let target = manager
            .begin_push(&session.vault_id, &session.header)
            .await?;
        let total = pending.len();
        report_upload_progress(reporter, 0, total);

        // Um lote por vez, confirmando logo apos o upload. Confirmar todos no
        // fim fazia uma falha no meio perder as confirmacoes dos anteriores,
        // que subiam duplicados na rodada seguinte.
        for (index, batch) in pending.iter().enumerate() {
            let file_id = manager
                .push_one(
                    &target,
                    &session.key,
                    &session.vault_id,
                    &session.cancel,
                    batch,
                )
                .await?;
            let mutation_id = batch.mutation_id;
            with_vault(vault, |vault| {
                vault.confirm_pushed(&session, mutation_id, &file_id)
            })?;
            report_upload_progress(reporter, index + 1, total);
        }
    }
    // Destino recem-trocado: os lotes ja confirmados no anterior sairam da
    // fila, entao so um snapshot leva a ele o que este aparelho tem.
    let needs_seed = with_vault(vault, |vault| {
        vault.authorize(&session)?;
        vault.sync_needs_seed()
    })?;
    let total_remote = fetched.remote_batch_count + pending.len();
    if needs_seed || total_remote >= REMOTE_COMPACTION_THRESHOLD {
        // Cursor relido DEPOIS de aplicar: `seen` e a lista de arquivos do
        // Drive que este aparelho absorveu, e e so isso que a compactacao pode
        // apagar.
        let (snapshot, absorbed) = with_vault(vault, |vault| {
            let snapshot = vault.snapshot_for_compaction(&session)?;
            let cursor = vault.sync_cursor(&session)?;
            Ok((snapshot, cursor.seen))
        })?;
        let file_id = manager
            .compact(
                reporter,
                &session.key,
                &session.vault_id,
                &session.cancel,
                &snapshot,
                &absorbed,
            )
            .await?;
        with_vault(vault, |vault| {
            vault.adopt_compaction(&session, &snapshot, &file_id)?;
            vault.mark_sync_seeded()
        })?;
    }

    Ok(())
}

/// Entra no cofre para uma operação curta e síncrona.
///
/// O cadeado nunca atravessa um `await`: a rede roda fora dele.
fn with_vault<T>(
    vault: &std::sync::Mutex<crate::libs::vault::VaultManager>,
    apply: impl FnOnce(&mut crate::libs::vault::VaultManager) -> Result<T>,
) -> Result<T> {
    let mut guard = vault
        .lock()
        .map_err(|_| anyhow!("Estado do cofre ficou inconsistente"))?;
    apply(&mut guard)
}

/// Progresso do envio. A camada de sincronia tem o seu `report_progress`
/// privado; aqui o laço de envio vive na fachada, então ele precisa do próprio.
fn report_upload_progress(reporter: &Reporter, done: usize, total: usize) {
    reporter.progress("uploading", done.min(total) as u32, total as u32);
}

/// Há uma rodada em andamento. A automática não dispara por cima dela.
pub(super) fn sync_running() -> bool {
    SYNC_RUNNING.load(Ordering::SeqCst)
}

/// Quando a última rodada deste processo terminou bem.
pub(super) fn last_sync_ok() -> Option<i64> {
    Some(LAST_SYNC_OK.load(Ordering::SeqCst)).filter(|at| *at > 0)
}
