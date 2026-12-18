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
use crate::libs::ssh::progress::Progress;
use crate::libs::ssh::session::UntrustedHost;
use crate::libs::ssh::{Credential, SshSession};
use crate::libs::vault::VaultManager;

use super::Backend;

/// Em que ponto a sessão está.
///
/// O bloco abre ANTES de a conexão existir, mostrando `Connecting`. Conectar
/// leva segundos — o log de um servidor com a porta fechada mostrou três — e
/// fazer isso dentro do callback congelava a interface inteira, contra a regra
/// do projeto de que nada bloqueante roda num callback do Slint.
pub enum SessionState {
    /// Conectada, sem shell: perfil so de SFTP, que apenas navega em arquivos.
    Browsing(Arc<SshSession>),
    Connecting,
    /// Falhou. O texto é o que o usuário lê dentro do bloco.
    Failed(String),
    /// Esperando o usuário confirmar a chave do host.
    AwaitingHost(String),
    Open(Box<LiveSession>),
}

/// Uma sessão que de fato conectou.
pub struct LiveSession {
    /// A sessao em si, para abrir mais canais -- SFTP usa a MESMA conexao.
    pub session: std::sync::Arc<SshSession>,
    /// Bytes digitados, a caminho do canal.
    pub input: mpsc::UnboundedSender<Vec<u8>>,
    /// Pedido de redimensionamento do PTY remoto.
    pub resize: mpsc::UnboundedSender<(u32, u32)>,
}

pub struct OpenSession {
    pub profile_id: String,
    pub label: String,
    pub connected_at: String,
    pub state: SessionState,
    /// Só arquivos, sem terminal.
    pub browse: bool,
    /// Colunas e linhas do bloco. O bloco diz o tamanho antes de o terminal
    /// remoto existir.
    pub size: (u32, u32),
    pub progress: Arc<Mutex<Progress>>,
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

    pub fn iter(&self) -> impl Iterator<Item = (&String, &OpenSession)> {
        self.open.iter()
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut OpenSession> {
        self.open.get_mut(id)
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

/// Dados de conexão do perfil, com o segredo lido na hora.
///
/// O segredo é buscado por registro e devolvido junto, para ser consumido e
/// descartado: não fica guardado em lugar nenhum da fachada.
pub(super) fn credential_of(
    vault: &VaultManager,
    profile: &ConnectionProfile,
) -> Result<Credential> {
    if let Some(keychain_id) = profile.keychain_id.as_deref() {
        let entry = vault.keychain_by_id(keychain_id)?;
        if let Some(key) = entry.private_key.clone() {
            return Ok(Credential::PrivateKey {
                key,
                passphrase: entry
                    .passphrase
                    .clone()
                    .map(SecretString::from)
                    .or(entry.password.clone()),
                public: entry.public_key.clone(),
            });
        }
        if let Some(password) = entry.password.clone() {
            return Ok(Credential::Password(password));
        }
        return Err(anyhow!("A credencial escolhida não tem senha nem chave"));
    }

    if let Some(key) = profile.private_key.clone() {
        return Ok(Credential::PrivateKey {
            key,
            passphrase: profile.password.clone(),
            public: None,
        });
    }
    if let Some(password) = profile.password.clone() {
        return Ok(Credential::Password(password));
    }

    Err(anyhow!("Esta conexão não tem senha nem chave"))
}

impl Backend {
    /// Confirma a chave de um host e a grava no cofre.
    pub fn trust_host(&self, host: &TrustedHost) -> Result<()> {
        self.vault()?.trust_host(host)
    }

    /// Envia bytes digitados para a sessão.
    pub fn session_send(&self, id: &str, bytes: Vec<u8>) {
        if let Ok(sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get(id) {
                if let SessionState::Open(live) = &session.state {
                    let _ = live.input.send(bytes);
                }
            }
        }
    }

    /// Avisa o PTY remoto do novo tamanho.
    pub fn session_resize(&self, id: &str, cols: u32, rows: u32) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get_mut(id) {
                session.size = (cols, rows);
                if let SessionState::Open(live) = &session.state {
                    let _ = live.resize.send((cols, rows));
                }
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
                None => return self.agent_screen_rows(session_id),
            }
        };

        emulator.lock().map(|term| term.rows()).unwrap_or_default()
    }
}

/// Abre o shell com PTY remoto e sobe a bomba de bytes.
///
/// Fora do `impl Backend` porque roda dentro da tarefa assíncrona, depois de o
/// `Backend` já ter devolvido o id para a interface.
pub(super) async fn open_shell_for(
    session: SshSession,
    emulator: Arc<Mutex<crate::libs::terminal::Emulator>>,
    redraw: Redraw,
    (cols, rows): (u32, u32),
) -> Result<LiveSession> {
    if let Ok(mut term) = emulator.lock() {
        term.resize(cols as u16, rows as u16);
    }
    let shared = std::sync::Arc::new(session);
    let channel = shared.open_shell(cols, rows).await?;

    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (resize_tx, mut resize_rx) = mpsc::unbounded_channel::<(u32, u32)>();

    tokio::spawn(async move {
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
                            // `stderr` vai para a mesma grade, como num terminal
                            // de verdade: o shell ja intercala os dois.
                            if let Ok(mut term) = emulator.lock() {
                                term.feed(&data);
                            }
                            redraw.notify();
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
                else => break,
            }
        }
    });

    Ok(LiveSession {
        session: shared,
        input: input_tx,
        resize: resize_tx,
    })
}

/// Hosts esperando confirmação, por sessão.
///
/// Global porque a tarefa assíncrona o preenche e a interface o consome no
/// aviso de redesenho; passar um canal por sessão complicaria mais do que
/// resolve, já que a lista é curta e efêmera.
pub(super) fn pending_challenges() -> &'static Mutex<Vec<(String, UntrustedHost)>> {
    static SLOT: std::sync::OnceLock<Mutex<Vec<(String, UntrustedHost)>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(Vec::new()))
}

impl Backend {
    /// Tira da fila um host que precisa de confirmação, se houver.
    pub fn take_pending_challenge(&self) -> Option<(String, UntrustedHost)> {
        pending_challenges().lock().ok()?.pop()
    }
}

impl Backend {
    /// Texto do estado quando a sessão ainda não tem grade.
    ///
    /// `None` quando ela está aberta: aí a grade é que manda.
    pub fn session_status(&self, session_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().ok()?;
        match &sessions.get(session_id)?.state {
            SessionState::Connecting => Some("Conectando...".to_string()),
            SessionState::AwaitingHost(text) => Some(text.clone()),
            SessionState::Failed(reason) => Some(format!("Nao foi possivel conectar: {}", reason)),
            // Sem grade a desenhar, o estado e o unico conteudo que o bloco de
            // arquivos tem para mostrar enquanto nada foi listado.
            SessionState::Browsing(_) => None,
            SessionState::Open(_) => None,
        }
    }
}

impl Backend {
    /// De qual perfil veio uma sessão.
    ///
    /// Necessário para repetir a conexão depois de o usuário confirmar o host:
    /// a confirmação chega com o id da SESSÃO, e conectar pede o do PERFIL.
    pub fn session_profile(&self, session_id: &str) -> Option<String> {
        let sessions = self.sessions.lock().ok()?;
        Some(sessions.get(session_id)?.profile_id.clone())
    }
}
