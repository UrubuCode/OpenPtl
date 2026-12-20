//! Os pedidos da IA. Os que organizam o cofre estão em `manage`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::connections::{Connection, Stop, MAX_CONNECTIONS};
use super::manage::Change;
use super::questions::{AgentAnswer, QuestionKind, ASK_LIMIT};
use super::{visible_command, AgentLink};
use crate::backend::sessions::credential_of;
use crate::libs::cancel::CancelToken;
use crate::libs::models::{AgentAccess, AgentMode, ConnectionProfile, ConnectionProtocol};
use crate::libs::ssh::exec::{Captured, Ended, ExecOutput};
use crate::libs::ssh::{ConnectError, SshSession};

const DEFAULT_SECONDS: u64 = 60;
const MAX_SECONDS: u64 = 600;
const CONNECT_LIMIT: Duration = Duration::from_secs(30);
/// O comando aparece inteiro na janela: maior que isto ninguém lê.
const MAX_COMMAND: usize = 8 * 1024;

const LOCKED: &str = "O cofre do OpenPtl está trancado. Peça ao usuário para destrancar.";
const OFF: &str = "O uso por IA está desligado. O usuário liga na página IA do OpenPtl.";
const NO_CONNECTION: &str = "Conexão inexistente ou encerrada. Use conectar de novo.";
const CANCELLED: &str = "A conexão foi cancelada.";
const CHANGED_HOST: &str = "A identidade deste servidor mudou, o que pode ser um ataque. \
                            O usuário precisa conectar pelo OpenPtl e conferir.";

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Request {
    List,
    Connect {
        server: String,
    },
    Execute {
        connection: String,
        command: String,
        #[serde(default)]
        timeout: Option<u64>,
    },
    Disconnect {
        connection: String,
    },
    Organization,
    Change {
        change: Change,
    },
    ImportTermius,
}

/// Uma ponte conectada.
pub(super) struct Client {
    pub id: u64,
    pub agent: String,
    pub gone: CancelToken,
}

/// O texto vai para a IA: diz o que houve e o que ela pode fazer.
pub(super) struct Refusal(pub String);

impl Refusal {
    /// A primeira frase: o resto é conselho para a IA, e não para o usuário.
    pub(super) fn reason(&self) -> &str {
        self.0.split(". ").next().unwrap_or_default()
    }
}

impl From<&str> for Refusal {
    fn from(text: &str) -> Self {
        Self(text.to_string())
    }
}

impl From<anyhow::Error> for Refusal {
    fn from(error: anyhow::Error) -> Self {
        Self(error.to_string())
    }
}

pub(super) type Answer = Result<Value, Refusal>;

impl AgentLink {
    pub(super) async fn handle(
        &self,
        client: &Client,
        request: Request,
        call: CancelToken,
    ) -> Answer {
        match request {
            Request::List => self.list(),
            Request::Connect { server } => self.connect(client, &server, call).await,
            Request::Execute {
                connection,
                command,
                timeout,
            } => {
                let seconds = timeout.unwrap_or(DEFAULT_SECONDS).clamp(1, MAX_SECONDS);
                let limit = Duration::from_secs(seconds);
                self.execute(client, &connection, &command, limit, call)
                    .await
            }
            Request::Disconnect { connection } => {
                let found = self.connections.get(&connection, client.id);
                found.ok_or(NO_CONNECTION)?.cut.cancel();
                Ok(json!({}))
            }
            Request::Organization => self.overview(),
            Request::Change { change } => self.change(client, change, call).await,
            Request::ImportTermius => self.import_termius(client, call).await,
        }
    }

    /// As permissões de agora e o sinal de que o cofre trancou.
    pub(super) fn gate(&self) -> Result<(AgentAccess, CancelToken), Refusal> {
        let vault = self.vault()?;
        let Ok(signal) = vault.lock_signal() else {
            return Err(LOCKED.into());
        };
        let access = vault.agent_access()?;
        if !access.enabled {
            return Err(OFF.into());
        }
        Ok((access, signal))
    }

    /// Só nome e id: o endereço não é preciso para usar.
    fn list(&self) -> Answer {
        let (access, _) = self.gate()?;
        let profiles = self.vault()?.connections_list()?;
        let servers: Vec<Value> = profiles
            .iter()
            .filter(|profile| profile.supports(ConnectionProtocol::Ssh))
            .filter(|profile| access.mode_of(&profile.id).is_some())
            .map(|profile| json!({ "id": profile.id, "name": profile.name }))
            .collect();
        Ok(json!({ "servers": servers }))
    }

    /// O perfil, se continua liberado. Sem credencial.
    fn released(&self, id: &str) -> Result<(ConnectionProfile, AgentMode, CancelToken), Refusal> {
        let (access, signal) = self.gate()?;
        let profiles = self.vault()?.connections_list()?;
        let found = profiles
            .into_iter()
            .find(|profile| profile.id == id && profile.supports(ConnectionProtocol::Ssh));
        // A mesma resposta para "não existe" e "não liberado".
        match (found, access.mode_of(id)) {
            (Some(profile), Some(mode)) => Ok((profile, mode, signal)),
            _ => Err("Servidor não liberado para IA. Use listar_servidores.".into()),
        }
    }

    async fn connect(&self, client: &Client, id: &str, call: CancelToken) -> Answer {
        let cut = self.cut_signal();
        let (profile, mode, vault) = self.released(id)?;
        let Some(_reserved) = self.connections.reserve() else {
            let text = format!("Já há {MAX_CONNECTIONS} conexões. Feche uma com desconectar.");
            return Err(Refusal(text));
        };
        let event = self
            .activity
            .start(&vault, &client.agent, &profile.name, "Conectar");
        let stop = Stop {
            call,
            access: cut.clone(),
            vault: vault.clone(),
        };
        let session = match self.open(client, &profile, mode, &stop).await {
            Ok(session) => session,
            Err(refusal) => {
                self.activity.update(event, refusal.reason(), "");
                self.journal
                    .warning(format!("IA não conectou em {}", profile.name));
                return Err(refusal);
            }
        };
        let (journal, name) = (self.journal.clone(), profile.name.clone());
        journal.info(format!("IA conectada em {name}: {}", client.agent));
        let connection = Connection {
            profile,
            session,
            client: client.id,
            mode,
            free: AtomicBool::new(false),
            cut: CancelToken::new(),
            busy: Default::default(),
        };
        // Daqui em diante a conexão vive enquanto a ponte viver, e não só
        // enquanto durar este pedido.
        let until = Stop {
            call: client.gone.clone(),
            access: cut,
            vault,
        };
        // A tela abre antes: a conexão pode ser cortada no mesmo instante.
        let id = uuid::Uuid::new_v4().to_string();
        let title = format!("IA · {}", describe(&connection.profile));
        self.screens
            .open(&id, &connection.profile.id, &title, &until.vault);
        let (screens, screen) = (Arc::clone(&self.screens), id.clone());
        let closed = move || {
            journal.info(format!("Conexão da IA com {name} encerrada"));
            screens.close(&screen);
        };
        self.connections.keep(id.clone(), connection, until, closed);
        self.activity.update(event, "conectada", "");
        Ok(json!({ "connection": id }))
    }

    async fn open(
        &self,
        client: &Client,
        profile: &ConnectionProfile,
        mode: AgentMode,
        stop: &Stop,
    ) -> Result<SshSession, Refusal> {
        let label = describe(profile);
        let ask = |kind| {
            self.questions
                .ask(kind, &label, &client.agent, ASK_LIMIT, stop)
        };
        let free = mode == AgentMode::Free;
        ask(QuestionKind::Connect { free }).await?;
        loop {
            // De novo: as permissões podem ter mudado com a pergunta na tela.
            self.still_released(profile, mode)?;
            let (credential, hosts) = {
                let vault = self.vault()?;
                let full = vault.profile_by_id(&profile.id)?;
                (credential_of(&vault, &full)?, vault.trusted_hosts()?)
            };
            let (host, port, user) = (&profile.host, profile.port, &profile.username);
            let opening = SshSession::connect(host, port, user, credential, &hosts);
            let opened = tokio::select! {
                biased;
                () = stop.wait() => return Err(CANCELLED.into()),
                opened = tokio::time::timeout(CONNECT_LIMIT, opening) => opened,
            };
            match opened {
                Err(_) => return Err("O servidor não respondeu em 30 segundos.".into()),
                Ok(Ok(session)) => {
                    let allowed = self.still_released(profile, mode);
                    if stop.is_set() || allowed.is_err() {
                        session.disconnect().await;
                        allowed?;
                        return Err(CANCELLED.into());
                    }
                    return Ok(session);
                }
                Ok(Err(ConnectError::HostNotTrusted(host))) if !host.changed => {
                    let fingerprint = format!("{} {}", host.key_type, host.fingerprint);
                    ask(QuestionKind::Host { fingerprint }).await?;
                    self.vault()?.trust_host(&host.presented)?;
                }
                Ok(Err(ConnectError::HostNotTrusted(_))) => return Err(CHANGED_HOST.into()),
                Ok(Err(error)) => return Err(Refusal(error.to_string())),
            }
        }
    }

    /// Continua liberado e é o mesmo servidor? O usuário confirmou ao conectar
    /// sabendo se os comandos seriam perguntados: afrouxar isso depois exige
    /// conectar de novo.
    fn still_released(&self, before: &ConnectionProfile, mode: AgentMode) -> Result<(), Refusal> {
        let (now, current, _) = self.released(&before.id)?;
        let same =
            now.host == before.host && now.port == before.port && now.username == before.username;
        if !same || (current == AgentMode::Free && mode == AgentMode::Ask) {
            return Err("O usuário mudou este servidor. Conecte de novo.".into());
        }
        Ok(())
    }

    async fn execute(
        &self,
        client: &Client,
        id: &str,
        command: &str,
        limit: Duration,
        call: CancelToken,
    ) -> Answer {
        if command.trim().is_empty() {
            return Err("O comando está vazio.".into());
        }
        if command.len() > MAX_COMMAND {
            return Err("Comando grande demais para o usuário conferir. Divida em partes.".into());
        }
        // Trancado ou desligado explica mais que "conexão não existe".
        let (_, vault) = self.gate()?;
        let connection = self.connections.get(id, client.id).ok_or(NO_CONNECTION)?;
        let Ok(_busy) = connection.busy.try_lock() else {
            return Err("Esta conexão já está executando um comando.".into());
        };
        let server = &connection.profile.name;
        let event = self.activity.start(&vault, &client.agent, server, command);
        self.screens
            .command(id, &client.agent, &visible_command(command));
        let stop = Stop {
            call,
            access: connection.cut.clone(),
            vault,
        };
        let outcome = self
            .confirm_and_run(client, id, &connection, command, limit, &stop, event)
            .await;
        match outcome {
            Ok(output) => {
                if output.ended == Ended::Lost {
                    connection.cut.cancel();
                }
                let text = summary(&output);
                self.screens.note(id, &text);
                let shown = [output.stdout.text(), output.stderr.text()].join("\n");
                self.activity.update(event, &text, shown.trim());
                self.journal
                    .info(format!("Comando da IA em {server}: {text}"));
                Ok(report(&output))
            }
            Err(refusal) => {
                self.screens.note(id, refusal.reason());
                self.activity.update(event, refusal.reason(), "");
                self.journal
                    .warning(format!("Comando da IA em {server} não executado"));
                Err(refusal)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn confirm_and_run(
        &self,
        client: &Client,
        id: &str,
        connection: &Connection,
        command: &str,
        limit: Duration,
        stop: &Stop,
        event: u64,
    ) -> Result<ExecOutput, Refusal> {
        let profile = &connection.profile;
        let (_, mode, _) = self.released(&profile.id)?;
        // O mais cuidadoso dos dois: apertar vale na hora, afrouxar só para
        // quem conectar de novo, vendo o aviso.
        let asks = mode == AgentMode::Ask || connection.mode == AgentMode::Ask;
        if asks && !connection.is_free() {
            self.screens.note(id, "Aguardando a sua confirmação…");
            let kind = QuestionKind::Command(command.to_string());
            let answer = self
                .questions
                .ask(kind, &describe(profile), &client.agent, ASK_LIMIT, stop)
                .await?;
            if answer == AgentAnswer::AllowAll {
                connection.free.store(true, Ordering::Relaxed);
            }
        }
        if let Err(refusal) = self.still_released(profile, AgentMode::Free) {
            connection.cut.cancel();
            return Err(refusal);
        }
        self.activity.update(event, "executando", "");

        let halt = CancelToken::new();
        let live = |data: &[u8], error| self.screens.output(id, data, error);
        let running = connection.session.exec(command, limit, &halt, live);
        tokio::pin!(running);
        loop {
            tokio::select! {
                done = &mut running => return Ok(done?),
                () = stop.wait(), if !halt.is_cancelled() => halt.cancel(),
            }
        }
    }
}

pub(super) fn describe(profile: &ConnectionProfile) -> String {
    let ConnectionProfile {
        name,
        username,
        host,
        port,
        ..
    } = profile;
    format!("{name} ({username}@{host}:{port})")
}

fn summary(output: &ExecOutput) -> String {
    match (output.ended, output.exit_code) {
        (Ended::TimedOut, _) => "prazo vencido; pode continuar no servidor".into(),
        (Ended::Lost, _) => "conexão perdida; pode continuar no servidor".into(),
        (Ended::Cancelled, _) => "interrompido; pode continuar no servidor".into(),
        (Ended::Finished, Some(code)) => format!("terminou com código {code}"),
        (Ended::Finished, None) => "terminou sem código de saída".into(),
    }
}

fn report(output: &ExecOutput) -> Value {
    let stream =
        |captured: &Captured| json!({ "text": captured.text(), "skipped": captured.omitted() });
    json!({
        "result": summary(output),
        "exit_code": output.exit_code,
        "output": stream(&output.stdout),
        "errors": stream(&output.stderr),
    })
}
