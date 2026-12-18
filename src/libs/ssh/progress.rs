//! Em que etapa uma conexão está, contada a quem conecta.

/// Na ordem em que acontecem.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Ler do cofre com o que entrar.
    #[default]
    Credential,
    /// Achar o servidor e abrir a porta.
    Reach,
    /// Conferir que é ele.
    Identity,
    /// Usuário e credencial.
    Enter,
    /// Terminal ou arquivos.
    Open,
}

/// Recebe cada passo, na hora. O texto nunca traz segredo.
pub type Report<'a> = &'a (dyn Fn(Stage, String) + Send + Sync);

/// Para quem não mostra as etapas.
pub fn silent(_: Stage, _: String) {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub time: String,
    pub stage: Stage,
    pub text: String,
}

/// O que uma conexão já fez.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    pub steps: Vec<Step>,
}

impl Progress {
    pub fn add(&mut self, stage: Stage, text: String) {
        self.stage = stage;
        self.steps.push(Step {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            stage,
            text,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::libs::models::SecretString;
    use crate::libs::ssh::test_server::{TestServer, PASSWORD, USER};
    use crate::libs::ssh::{Credential, SshSession};

    async fn attempt(port: u16, password: &str, server: &TestServer) -> (Progress, Option<String>) {
        let progress = Mutex::new(Progress::default());
        let report = |stage, text| progress.lock().expect("etapas").add(stage, text);
        let credential = Credential::Password(SecretString::from(password.to_string()));
        let hosts = std::slice::from_ref(&server.host_key);
        let done =
            SshSession::connect_with("127.0.0.1", port, USER, credential, hosts, &report).await;
        let error = done.err().map(|error| error.to_string());
        (progress.into_inner().expect("etapas"), error)
    }

    #[tokio::test]
    async fn each_failure_stops_at_its_own_stage_and_says_why() {
        let server = TestServer::start().await;
        let (done, error) = attempt(server.port, PASSWORD, &server).await;
        assert!(error.is_none());
        assert_eq!(done.stage, Stage::Enter);
        let stages: Vec<_> = done.steps.iter().map(|step| step.stage).collect();
        assert!(stages.is_sorted() && stages.contains(&Stage::Identity));
        assert!(done.steps.iter().all(|step| !step.text.contains(PASSWORD)));

        let (refused, error) = attempt(server.port, "errada-de-proposito", &server).await;
        assert_eq!(refused.stage, Stage::Enter);
        assert!(error.expect("recusa").contains("recusou"));
        let text = format!("{refused:?}");
        assert!(text.contains("O servidor aceita") && !text.contains("errada-de-proposito"));

        // Uma porta que estava livre agora há pouco.
        let free = std::net::TcpListener::bind("127.0.0.1:0").expect("porta");
        let port = free.local_addr().expect("endereço").port();
        drop(free);
        let (closed, error) = attempt(port, PASSWORD, &server).await;
        assert_eq!(closed.stage, Stage::Reach);
        assert!(error.expect("fechada").contains("porta"));
    }
}
