//! Which stage a connection is at, told to whoever is connecting.

/// In the order they happen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// Read from the vault what is needed to sign in.
    #[default]
    Credential,
    /// Find the server and open the port.
    Reach,
    /// Check that it is the right one.
    Identity,
    /// User and credential.
    Enter,
    /// Terminal or files.
    Open,
}

/// What a step says, in both languages at once.
///
/// The journal takes `logged` and the screen takes `shown`. One string
/// could not serve both: the journal must be English so a report is
/// readable by whoever receives it, and the screen must be the person's
/// language. Neither carries a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub logged: String,
    pub shown: String,
}

impl Said {
    /// A sentence from the catalogue: English in the journal, translated on
    /// the screen.
    pub fn tr(english: &str) -> Self {
        Self {
            logged: english.to_owned(),
            shown: crate::lang::tr(english),
        }
    }

    /// The same, with its `{}` placeholders filled by values the person is
    /// already looking at (a host, a user, a port), never a credential.
    pub fn tr_args(english: &str, arguments: &[&dyn std::fmt::Display]) -> Self {
        let mut logged = english.to_owned();
        for value in arguments {
            logged = logged.replacen("{}", &value.to_string(), 1);
        }
        Self {
            logged,
            shown: crate::lang::tr_args(english, arguments),
        }
    }

    /// A value that reads the same either way: a fingerprint, a host.
    #[cfg(test)]
    pub fn plain(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            logged: text.clone(),
            shown: text,
        }
    }

    /// A sentence that wraps another step, such as a jump host's.
    pub fn around(english: &str, inner: Said) -> Self {
        Self {
            logged: Self::tr_args(english, &[&inner.logged]).logged,
            shown: crate::lang::tr_args(english, &[&inner.shown]),
        }
    }
}

/// Receives each step, right away. The text never carries a secret.
pub type Report<'a> = &'a (dyn Fn(Stage, Said) + Send + Sync);

/// For whoever does not show the steps.
pub fn silent(_: Stage, _: Said) {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub time: String,
    pub stage: Stage,
    pub text: String,
}

/// What a connection has already done.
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
        let report = |stage, said: Said| progress.lock().expect("steps").add(stage, said.shown);
        let credential = Credential::Password(SecretString::from(password.to_string()));
        let hosts = std::slice::from_ref(&server.host_key);
        let done =
            SshSession::connect_with("127.0.0.1", port, USER, credential, hosts, &report).await;
        let error = done.err().map(|error| error.to_string());
        (progress.into_inner().expect("steps"), error)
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
        assert!(error.expect("refusal").contains("refused"));
        let text = format!("{refused:?}");
        assert!(text.contains("The server accepts") && !text.contains("errada-de-proposito"));

        // A port that was free a moment ago.
        let free = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
        let port = free.local_addr().expect("address").port();
        drop(free);
        let (closed, error) = attempt(port, PASSWORD, &server).await;
        assert_eq!(closed.stage, Stage::Reach);
        assert!(error.expect("closed").contains("closed"));
    }

    #[test]
    fn a_step_journals_english_and_shows_the_translation() {
        // Looked up by name: putting a language in force is global and would
        // race every other test in the process.
        let translated = crate::lang::text_in("pt-BR", "Access granted");
        let said = Said::tr("Access granted");
        assert_eq!(said.logged, "Access granted");
        assert_eq!(said.shown, crate::lang::tr("Access granted"));
        assert!(translated.is_some_and(|text| text != said.logged));

        let with = Said::tr_args("Signing in as {} with a password", &[&"root"]);
        assert_eq!(with.logged, "Signing in as root with a password");

        let plain = Said::plain("SHA256:abc");
        assert_eq!(plain.logged, plain.shown);

        let wrapped = Said::around("Jump host: {}", Said::tr("Access granted"));
        assert_eq!(wrapped.logged, "Jump host: Access granted");
    }
}
