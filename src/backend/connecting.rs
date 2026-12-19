//! Abrir uma sessão, etapa por etapa, e tentar de novo na mesma sessão.

use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};

use super::sessions::{credential_of, open_shell_for, pending_challenges};
use super::sessions::{OpenSession, SessionState};
use super::Backend;
use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::{ConnectionProfile, ConnectionProtocol};
use crate::libs::ssh::progress::{Progress, Stage, Step};
use crate::libs::ssh::{ConnectError, Credential, SshSession};

/// Uma conexão que ainda não abriu, ou que falhou.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectView {
    pub session: String,
    pub label: String,
    pub stage: Stage,
    pub steps: Vec<Step>,
    /// Por que parou.
    pub failure: Option<String>,
    /// Espera o usuário conferir o servidor.
    pub waiting: bool,
}

impl ConnectView {
    /// O que conferir, conforme onde parou.
    pub fn hint(&self) -> &'static str {
        match self.stage {
            _ if self.failure.is_none() => "",
            Stage::Credential => "Edite a conexão e preencha o que falta.",
            Stage::Reach => {
                "Confira o endereço e a porta. Se o servidor só responde por VPN ou tem \
                 firewall, veja se este computador chega até ele."
            }
            Stage::Identity => {
                "Confira com quem cuida do servidor. As identidades aceitas ficam em Known Hosts."
            }
            Stage::Enter => "Confira o usuário e a senha ou chave escolhida na conexão.",
            Stage::Open => {
                "O acesso funcionou, mas o servidor não abriu a sessão para este usuário."
            }
        }
    }

    /// Para mandar a quem for ajudar.
    pub fn log(&self) -> String {
        let steps = self.steps.iter();
        let mut lines: Vec<_> = steps.map(|s| format!("{}  {}", s.time, s.text)).collect();
        lines.insert(0, self.label.clone());
        lines.extend(self.failure.clone());
        lines.join("\n")
    }
}

impl Backend {
    /// Abre uma sessão, SEM bloquear.
    ///
    /// Devolve o id na hora, para a interface já criar o bloco. O resto segue em
    /// segundo plano, e toda falha aparece no bloco: antes, a falta de senha era
    /// devolvida como erro que nenhuma tela mostrava, e o clique parecia morto.
    pub fn session_open(&self, profile_id: &str, browse_only: bool) -> Result<String> {
        let profile = self.connection(profile_id)?;
        let id = uuid::Uuid::now_v7().to_string();
        let session = OpenSession {
            profile_id: profile.id.clone(),
            label: format!("{}@{}", profile.username, profile.host),
            connected_at: chrono::Utc::now().format("%H:%M:%S").to_string(),
            state: SessionState::Connecting,
            // Quem decide e o clique, nao o perfil: o mesmo perfil costuma
            // suportar os dois, e "Abrir arquivos" tem de abrir arquivos.
            browse: browse_only || !profile.supports(ConnectionProtocol::Ssh),
            size: (80, 24),
            progress: Arc::default(),
            emulator: Arc::new(Mutex::new(crate::libs::terminal::Emulator::new(80, 24))),
        };
        self.sessions
            .lock()
            .map_err(|_| anyhow!("Estado das sessoes ficou inconsistente"))?
            .insert(id.clone(), session);
        self.session_start(&id);
        Ok(id)
    }

    /// De novo, no mesmo bloco e com o que a conexão tem agora.
    pub fn session_retry(&self, id: &str) {
        let ready = self.sessions.lock().is_ok_and(|mut sessions| {
            let Some(session) = sessions.get_mut(id) else {
                return false;
            };
            let stopped = matches!(
                session.state,
                SessionState::Failed(_) | SessionState::AwaitingHost(_)
            );
            if stopped {
                session.state = SessionState::Connecting;
                session.progress = Arc::default();
            }
            stopped
        });
        if ready {
            self.session_start(id);
        }
    }

    /// O usuário não confirmou o servidor.
    pub fn session_refuse_host(&self, id: &str) {
        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get_mut(id) {
                let text = "Você não confirmou a identidade do servidor.";
                session.state = SessionState::Failed(text.into());
            }
        }
        self.redraw.notify();
    }

    /// As conexões que ainda não abriram.
    pub fn connecting(&self) -> Vec<ConnectView> {
        let Ok(sessions) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut views: Vec<_> = sessions
            .iter()
            .filter_map(|(id, session)| {
                let (failure, waiting) = match &session.state {
                    SessionState::Connecting => (None, false),
                    SessionState::AwaitingHost(_) => (None, true),
                    SessionState::Failed(reason) => (Some(reason.clone()), false),
                    SessionState::Open(_) | SessionState::Browsing(_) => return None,
                };
                let progress = session.progress.lock().ok()?.clone();
                Some(ConnectView {
                    session: id.clone(),
                    label: session.label.clone(),
                    stage: progress.stage,
                    steps: progress.steps,
                    failure,
                    waiting,
                })
            })
            .collect();
        views.sort_by(|a, b| a.session.cmp(&b.session));
        views
    }

    /// Com o que entrar, lido agora. O segredo é consumido pela tentativa.
    fn session_access(
        &self,
        profile_id: &str,
    ) -> Result<(ConnectionProfile, Credential, Vec<TrustedHost>)> {
        let vault = self.vault()?;
        let profile = vault.profile_by_id(profile_id)?;
        if profile.username.is_empty() {
            return Err(anyhow!("Esta conexão não tem usuário"));
        }
        let credential = credential_of(&vault, &profile)?;
        Ok((profile, credential, vault.trusted_hosts()?))
    }

    fn session_start(&self, id: &str) {
        let Some((profile_id, browse, progress, emulator)) =
            self.sessions.lock().ok().and_then(|sessions| {
                let session = sessions.get(id)?;
                Some((
                    session.profile_id.clone(),
                    session.browse,
                    Arc::clone(&session.progress),
                    Arc::clone(&session.emulator),
                ))
            })
        else {
            return;
        };
        let (journal, redraw) = (self.journal(), self.redraw.clone());
        let report = report_to(progress, journal.clone(), redraw.clone());
        report(Stage::Credential, "Lendo a credencial do cofre".into());

        let sessions = Arc::clone(&self.sessions);
        let finishing = id.to_string();
        let (failed, finished) = (journal.clone(), redraw.clone());
        let finish = move |state: SessionState| {
            if let SessionState::Failed(reason) = &state {
                failed.error(format!("Conexao falhou: {reason}"));
            }
            if let Ok(mut sessions) = sessions.lock() {
                if let Some(session) = sessions.get_mut(&finishing) {
                    session.state = state;
                }
            }
            finished.notify();
            finishing
        };

        let (profile, credential, hosts) = match self.session_access(&profile_id) {
            Ok(access) => access,
            Err(error) => {
                finish(SessionState::Failed(error.to_string()));
                return;
            }
        };
        let label = format!("{}@{}", profile.username, profile.host);
        let sessions = Arc::clone(&self.sessions);
        let opening = id.to_string();
        if let Ok(mut sessions) = sessions.lock() {
            // O usuário pode ter mudado a conexão antes de tentar de novo.
            if let Some(session) = sessions.get_mut(&opening) {
                session.label = label.clone();
            }
        }

        self.runtime.spawn(async move {
            let (host, port) = (&profile.host, profile.port);
            let user = &profile.username;
            let connecting =
                SshSession::connect_with(host, port, user, credential, &hosts, &report);
            let mut challenge = None;
            let next = match connecting.await {
                Ok(session) if browse => {
                    report(Stage::Open, "Abrindo os arquivos".into());
                    SessionState::Browsing(Arc::new(session))
                }
                Ok(session) => {
                    report(Stage::Open, "Abrindo o terminal".into());
                    let size = sessions
                        .lock()
                        .ok()
                        .and_then(|sessions| sessions.get(&opening).map(|s| s.size))
                        .unwrap_or((80, 24));
                    match open_shell_for(session, emulator, redraw.clone(), size).await {
                        Ok(live) => {
                            journal.info(format!("Sessao aberta com {label}"));
                            SessionState::Open(Box::new(live))
                        }
                        Err(error) => {
                            SessionState::Failed(format!("Falha ao abrir o shell: {error}"))
                        }
                    }
                }
                Err(ConnectError::HostNotTrusted(detail)) => {
                    let text = match detail.changed {
                        true => "A identidade deste servidor MUDOU",
                        false => "Servidor novo: confira a identidade dele",
                    };
                    report(Stage::Identity, text.into());
                    challenge = Some(*detail);
                    SessionState::AwaitingHost(text.into())
                }
                Err(error) => SessionState::Failed(error.to_string()),
            };
            let id = finish(next);

            // A plataforma do servidor, depois de a sessão já estar de pé.
            // Só agora: um `cat` antes disso atrasaria a abertura por um
            // ícone, e o usuário espera ver o terminal, não um enfeite.
            sniff_platform(&sessions, &id, &profile_id, redraw.clone()).await;

            if let Some(detail) = challenge {
                if let Ok(mut slot) = pending_challenges().lock() {
                    slot.push((id, detail));
                }
                // De novo, agora com a pergunta na fila.
                report(Stage::Identity, "Esperando a sua confirmação".into());
            }
        });
    }
}

/// Guarda a etapa, avisa a tela e deixa no registro.
fn report_to(
    progress: Arc<Mutex<Progress>>,
    journal: crate::libs::journal::Journal,
    redraw: super::sessions::Redraw,
) -> impl Fn(Stage, String) + Send + Sync + 'static {
    move |stage, text| {
        journal.info(text.clone());
        if let Ok(mut progress) = progress.lock() {
            progress.add(stage, text);
        }
        redraw.notify();
    }
}

/// Pergunta ao servidor que sistema ele roda e guarda a resposta.
///
/// Fora do caminho da conexão: se falhar, se demorar ou se o servidor não
/// souber responder, a sessão segue igual. Não saber a plataforma é um
/// resultado legítimo, e um ícone não justifica arriscar uma conexão que
/// funciona.
async fn sniff_platform(
    sessions: &super::sessions::SharedSessions,
    session_id: &str,
    profile_id: &str,
    redraw: super::sessions::Redraw,
) {
    // Já se sabe desta conexão: perguntar de novo a cada abertura gastaria um
    // comando por conexão para confirmar o que não muda.
    if !crate::libs::platform::store::get(profile_id).is_empty() {
        return;
    }

    let live = sessions.lock().ok().and_then(|sessions| {
        sessions.get(session_id).and_then(|open| match &open.state {
            SessionState::Open(live) => Some(Arc::clone(&live.session)),
            SessionState::Browsing(session) => Some(Arc::clone(session)),
            _ => None,
        })
    });

    let Some(session) = live else {
        return;
    };

    let found = session.detect_platform().await;
    if found.is_empty() {
        return;
    }

    crate::libs::platform::store::remember(profile_id, &found);
    redraw.notify();
}
