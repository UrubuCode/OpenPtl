//! Sessões SSH abertas, indexadas por id.
//!
//! As sessões vivem em Rust, não na interface: o `CLAUDE.md` exige que um bloco
//! seja só uma visão de uma sessão, para que ele possa ser arrastado para fora
//! e virar janela própria. Guardar a sessão aqui, por id, é o que torna isso
//! possível sem reabrir a conexão.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};
use tokio::sync::mpsc;

use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::{ConnectionProfile, SecretString};
use crate::libs::ssh::{ConnectError, Credential, SshSession};

use super::Backend;

/// O que uma sessão aberta guarda.
pub struct OpenSession {
    /// A sessao em si, para abrir mais canais -- SFTP usa a MESMA conexao.
    pub session: std::sync::Arc<SshSession>,
    pub profile_id: String,
    pub label: String,
    pub connected_at: String,
    /// Bytes digitados, a caminho do canal.
    pub input: mpsc::UnboundedSender<Vec<u8>>,
    /// Pedido de redimensionamento do PTY remoto.
    pub resize: mpsc::UnboundedSender<(u32, u32)>,
    /// A grade desta sessao. Fica com a sessao e nao com o bloco: o CLAUDE.md
    /// exige que um bloco possa virar janela propria, e para isso qualquer
    /// janela tem de poder desenhar a mesma sessao.
    pub emulator: Arc<Mutex<crate::libs::terminal::Emulator>>,
}

/// Tudo o que está aberto agora.
#[derive(Default)]
pub struct Sessions {
    open: HashMap<String, OpenSession>,
}

impl Sessions {
    pub fn insert(&mut self, id: String, session: OpenSession) {
        self.open.insert(id, session);
    }

    pub fn remove(&mut self, id: &str) -> Option<OpenSession> {
        self.open.remove(id)
    }

    pub fn get(&self, id: &str) -> Option<&OpenSession> {
        self.open.get(id)
    }

    pub fn rows(&self) -> Vec<(String, String, String, String)> {
        let mut rows: Vec<_> = self
            .open
            .iter()
            .map(|(id, session)| {
                (
                    id.clone(),
                    session.profile_id.clone(),
                    session.label.clone(),
                    session.connected_at.clone(),
                )
            })
            .collect();
        rows.sort_by(|a, b| a.3.cmp(&b.3));
        rows
    }
}

/// Alça compartilhada do mapa de sessões.
pub type SharedSessions = Arc<Mutex<Sessions>>;

/// Quem avisa a interface de que a grade mudou.
///
/// Um `Fn` guardado, e nao um canal: a interface precisa voltar pelo laco de
/// eventos do Slint, e so ela sabe fazer isso.
/// O que a interface registra para ser avisada.
type RedrawCallback = Arc<dyn Fn() + Send + Sync>;

#[derive(Default, Clone)]
pub struct Redraw {
    callback: Arc<Mutex<Option<RedrawCallback>>>,
}

impl Redraw {
    pub fn set(&self, callback: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut slot) = self.callback.lock() {
            *slot = Some(Arc::new(callback));
        }
    }

    pub fn notify(&self) {
        let callback = self.callback.lock().ok().and_then(|slot| slot.clone());
        if let Some(callback) = callback {
            callback();
        }
    }
}

/// O que o chamador precisa saber depois de uma tentativa de conexão.
pub enum ConnectOutcome {
    /// Conectou. O id é o da sessão aberta.
    Connected {
        id: String,
    },
    /// O host precisa ser confirmado antes de tentar de novo.
    NeedsHostConfirmation {
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
        known_fingerprint: Option<String>,
        changed: bool,
        presented: TrustedHost,
    },
    Refused(String),
}

impl Backend {
    /// Dados de conexão do perfil, com o segredo lido na hora.
    ///
    /// O segredo é buscado por registro e devolvido junto, para ser consumido e
    /// descartado: não fica guardado em lugar nenhum da fachada.
    fn credential_for(&self, profile: &ConnectionProfile) -> Result<Credential> {
        if let Some(keychain_id) = profile.keychain_id.as_deref() {
            let entry = self.keychain_entry(keychain_id)?;
            if let Some(key) = entry.private_key.clone() {
                return Ok(Credential::PrivateKey {
                    key,
                    passphrase: entry.password.clone(),
                });
            }
            if let Some(password) = entry.password.clone() {
                return Ok(Credential::Password(password));
            }
            return Err(anyhow!("A credencial escolhida nao tem senha nem chave"));
        }

        if let Some(key) = profile.private_key.clone() {
            return Ok(Credential::PrivateKey {
                key,
                passphrase: profile.password.clone(),
            });
        }
        if let Some(password) = profile.password.clone() {
            return Ok(Credential::Password(password));
        }

        Err(anyhow!("Esta conexao nao tem senha nem chave privada"))
    }

    /// Confirma a chave de um host e a grava no cofre.
    pub fn trust_host(&self, host: &TrustedHost) -> Result<()> {
        self.vault()?.trust_host(host)
    }

    /// Abre uma sessão para um perfil.
    ///
    /// Host desconhecido não conecta: devolve `NeedsHostConfirmation` e espera
    /// o usuário confirmar a impressão digital, como a regra do produto manda.
    pub fn session_open(&self, profile_id: &str) -> ConnectOutcome {
        let profile = match self.connection(profile_id) {
            Ok(value) => value,
            Err(error) => return ConnectOutcome::Refused(error.to_string()),
        };
        let credential = match self.credential_for(&profile) {
            Ok(value) => value,
            Err(error) => return ConnectOutcome::Refused(error.to_string()),
        };
        let hosts = match self.vault().and_then(|vault| vault.trusted_hosts()) {
            Ok(value) => value,
            Err(error) => return ConnectOutcome::Refused(error.to_string()),
        };

        let host = profile.host.clone();
        let port = profile.port;
        let username = profile.username.clone();

        let connected = self.runtime.block_on(async move {
            SshSession::connect(&host, port, &username, credential, &hosts).await
        });

        match connected {
            Ok(session) => self.register_session(&profile, session),
            Err(ConnectError::HostNotTrusted(detail)) => ConnectOutcome::NeedsHostConfirmation {
                host: detail.host,
                port: detail.port,
                key_type: detail.key_type,
                fingerprint: detail.fingerprint,
                known_fingerprint: detail.known_fingerprint,
                changed: detail.changed,
                presented: detail.presented,
            },
            Err(ConnectError::HostRevoked { host }) => ConnectOutcome::Refused(format!(
                "A chave de {} esta revogada no cofre. Remova a revogacao antes de conectar.",
                host
            )),
            Err(ConnectError::Failed(error)) => ConnectOutcome::Refused(error.to_string()),
        }
    }

    /// Guarda a sessão e sobe o canal de shell.
    fn register_session(&self, profile: &ConnectionProfile, session: SshSession) -> ConnectOutcome {
        let id = uuid::Uuid::now_v7().to_string();
        let shared = std::sync::Arc::new(session);
        let (input_tx, mut input_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (resize_tx, mut resize_rx) = mpsc::unbounded_channel::<(u32, u32)>();

        let channel = match self.runtime.block_on(shared.open_shell(80, 24)) {
            Ok(value) => value,
            Err(error) => return ConnectOutcome::Refused(error.to_string()),
        };

        let journal = self.journal();
        let label = format!("{}@{}", profile.username, profile.host);
        journal.info(format!("Sessao aberta com {}", label));

        // A grade fica com a sessao, nao com o bloco: o CLAUDE.md exige que um
        // bloco possa virar janela propria, e para isso qualquer janela tem de
        // poder desenhar a mesma sessao.
        let emulator = std::sync::Arc::new(std::sync::Mutex::new(
            crate::libs::terminal::Emulator::new(80, 24),
        ));
        let for_task = std::sync::Arc::clone(&emulator);
        let notify = self.redraw.clone();
        let on_output = move || notify.notify();
        // A bomba de bytes vive na runtime: nada disso roda na thread da
        // interface, e a saida do terminal chega por canal.
        self.runtime.spawn(async move {
            let emulator = for_task;
            let mut channel = channel;
            loop {
                tokio::select! {
                    Some(bytes) = input_rx.recv() => {
                        if channel.data(bytes.as_slice()).await.is_err() {
                            break;
                        }
                    }
                    Some((cols, rows)) = resize_rx.recv() => {
                        if let Ok(mut term) = emulator.lock() {
                            term.resize(cols as u16, rows as u16);
                        }
                        let _ = channel.window_change(cols, rows, 0, 0).await;
                    }
                    message = channel.wait() => {
                        match message {
                            Some(russh::ChannelMsg::Data { data })
                            | Some(russh::ChannelMsg::ExtendedData { data, .. }) => {
                                // Saida do servidor alimenta o parser. `stderr`
                                // vai para a mesma grade, como num terminal de
                                // verdade: o shell ja intercala os dois.
                                if let Ok(mut term) = emulator.lock() {
                                    term.feed(&data);
                                }
                                on_output();
                            }
                            Some(_) => {}
                            None => break,
                        }
                    }
                    else => break,
                }
            }
        });

        self.sessions
            .lock()
            .map(|mut sessions| {
                sessions.insert(
                    id.clone(),
                    OpenSession {
                        session: std::sync::Arc::clone(&shared),
                        emulator: std::sync::Arc::clone(&emulator),
                        profile_id: profile.id.clone(),
                        label,
                        connected_at: chrono::Utc::now().format("%H:%M:%S").to_string(),
                        input: input_tx,
                        resize: resize_tx,
                    },
                );
            })
            .ok();

        ConnectOutcome::Connected { id }
    }

    /// Envia bytes digitados para a sessão.
    pub fn session_send(&self, id: &str, bytes: Vec<u8>) {
        if let Ok(sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get(id) {
                let _ = session.input.send(bytes);
            }
        }
    }

    /// Avisa o PTY remoto do novo tamanho.
    pub fn session_resize(&self, id: &str, cols: u32, rows: u32) {
        if let Ok(sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get(id) {
                let _ = session.resize.send((cols, rows));
            }
        }
    }

    pub fn session_close(&self, id: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.remove(id);
        }
        self.journal().info("Sessao encerrada".to_string());
    }

    /// Sessões abertas, para a interface listar.
    pub fn session_rows(&self) -> Vec<(String, String, String, String)> {
        self.sessions
            .lock()
            .map(|sessions| sessions.rows())
            .unwrap_or_default()
    }
}

/// Segredo consumido por uma autenticação e descartado em seguida.
pub type ConsumedSecret = SecretString;

/// Uma entrada do diretório remoto, como a interface precisa dela.
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at: String,
}

impl Backend {
    /// Lista um diretório remoto pela sessão aberta.
    ///
    /// Usa a MESMA conexão do shell: um canal novo, não uma conexão nova. Sem
    /// isso cada painel de arquivos custaria outro handshake e outra
    /// autenticação.
    pub fn sftp_list(&self, session_id: &str, path: &str) -> Result<Vec<RemoteEntry>> {
        let session = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| anyhow!("Estado das sessoes ficou inconsistente"))?;
            let open = sessions
                .get(session_id)
                .ok_or_else(|| anyhow!("Sessao nao esta aberta"))?;
            std::sync::Arc::clone(&open.session)
        };

        let requested = if path.trim().is_empty() {
            ".".to_string()
        } else {
            path.to_string()
        };

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            let canonical = sftp
                .canonicalize(&requested)
                .await
                .unwrap_or_else(|_| requested.clone());

            let mut out = Vec::new();
            for entry in sftp.read_dir(&canonical).await? {
                let name = entry.file_name();
                if name == "." || name == ".." {
                    continue;
                }

                let joined = if canonical.ends_with('/') {
                    format!("{}{}", canonical, name)
                } else {
                    format!("{}/{}", canonical, name)
                };

                out.push(RemoteEntry {
                    name,
                    path: joined,
                    is_dir: entry.file_type().is_dir(),
                    size: entry.metadata().size.unwrap_or(0),
                    modified_at: entry
                        .metadata()
                        .modified()
                        .ok()
                        .and_then(|time| {
                            time.duration_since(std::time::UNIX_EPOCH)
                                .ok()
                                .map(|elapsed| elapsed.as_secs() as i64)
                        })
                        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
                        .map(|moment| moment.format("%d/%m/%Y %H:%M").to_string())
                        .unwrap_or_default(),
                });
            }

            // Pastas antes de arquivos, cada grupo em ordem alfabetica.
            out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
            Ok(out)
        })
    }

    /// O diretório pai de um caminho remoto.
    pub fn sftp_parent(path: &str) -> String {
        match path.trim_end_matches('/').rfind('/') {
            Some(0) | None => "/".to_string(),
            Some(cut) => path[..cut].to_string(),
        }
    }
}

impl Backend {
    /// Define quem é avisado quando chega saída de terminal.
    pub fn on_terminal_output(&self, callback: impl Fn() + Send + Sync + 'static) {
        self.redraw.set(callback);
    }

    /// A grade visível de uma sessão.
    ///
    /// Devolve vazio para sessão que não existe, em vez de erro: a interface
    /// pergunta a cada redesenho, e uma sessão que acabou de fechar não é
    /// condição excepcional.
    pub fn terminal_rows(&self, session_id: &str) -> Vec<crate::libs::terminal::Row> {
        let emulator = {
            let Ok(sessions) = self.sessions.lock() else {
                return Vec::new();
            };
            match sessions.get(session_id) {
                Some(open) => Arc::clone(&open.emulator),
                None => return Vec::new(),
            }
        };

        emulator.lock().map(|term| term.rows()).unwrap_or_default()
    }
}
