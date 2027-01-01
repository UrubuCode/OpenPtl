//! A connection with nothing to sign in with: the person gives a password or a
//! private key in the window, and it is saved on the connection.
//!
//! None of it ever goes near the application: not in an answer, not in the
//! activity and not in the journal.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use super::connections::Stop;
use super::escalate::{Want, NOT_AGAIN};
use super::questions::QuestionKind;
use super::requests::{describe, Client, Refusal};
use super::AgentLink;
use crate::lang::tr;
use crate::libs::models::{AgentMode, ConnectionProfile, SecretString};
use crate::libs::vault::VaultManager;
use crate::permissions;

/// Far beyond any private key, certificate included.
const MAX_KEY_FILE: u64 = 64 * 1024;
const MISSING: &str = "This connection has neither a password nor a key, and the user did not \
                       provide one.";

/// What the person typed or chose in the window.
#[derive(Debug, Default)]
pub struct TypedCredential {
    pub key_file: Option<PathBuf>,
    pub password: SecretString,
    pub passphrase: SecretString,
}

/// The same, read and checked.
pub(super) enum Given {
    Password(SecretString),
    Key {
        key: SecretString,
        passphrase: Option<SecretString>,
    },
}

/// The errors are shown in the window, and never quote the file.
fn checked(typed: TypedCredential) -> Result<Given, String> {
    let Some(path) = typed.key_file else {
        if typed.password.expose().trim().is_empty() {
            return Err(tr("Choose a private key file or type a password."));
        }
        return Ok(Given::Password(typed.password));
    };
    let key = read_key(&path).ok_or_else(|| tr("Could not read the key file."))?;
    let passphrase = Some(typed.passphrase).filter(|value| !value.is_empty());
    russh::keys::decode_secret_key(key.expose(), passphrase.as_ref().map(|p| p.expose()))
        .map_err(|_| tr("This file is not a private key, or the passphrase is wrong."))?;
    Ok(Given::Key { key, passphrase })
}

fn read_key(path: &Path) -> Option<SecretString> {
    let mut text = String::new();
    let file = std::fs::File::open(path).ok()?;
    let read = file.take(MAX_KEY_FILE + 1).read_to_string(&mut text);
    let secret = SecretString::from(text);
    (read.ok()? as u64 <= MAX_KEY_FILE).then_some(secret)
}

/// The same cases `credential_of` refuses.
fn lacking(vault: &VaultManager, profile: &ConnectionProfile) -> anyhow::Result<bool> {
    Ok(match profile.keychain_id.as_deref() {
        Some(id) => {
            let entry = vault.keychain_by_id(id)?;
            entry.private_key.is_none() && entry.password.is_none()
        }
        None => profile.private_key.is_none() && profile.password.is_none(),
    })
}

impl AgentLink {
    /// The window's answer to the credential question on screen.
    pub(super) fn give_credential(&self, id: u64, typed: TypedCredential) -> Result<(), String> {
        let asked = self.questions.current();
        if !asked.is_some_and(|q| q.id == id && q.kind == QuestionKind::Credential) {
            return Err(tr("This question is no longer open."));
        }
        self.questions.give(id, checked(typed)?);
        Ok(())
    }

    pub(super) fn lacks_credential(&self, id: &str) -> Result<bool, Refusal> {
        let vault = self.vault()?;
        let profile = vault.profile_by_id(id)?;
        Ok(lacking(&vault, &profile)?)
    }

    /// Asks the person and saves what they give on the connection.
    pub(super) async fn obtain_credential(
        &self,
        client: &Client,
        profile: &ConnectionProfile,
        mode: AgentMode,
        stop: &Stop,
    ) -> Result<(), Refusal> {
        let _turn = self.escalation.turn(stop).await?;
        if !self.lacks_credential(&profile.id)? {
            return Ok(());
        }
        let subject = vec![Want::Credential(profile.id.clone())];
        if self.escalation.is_quiet(&client.key, &subject) {
            return Err(Refusal(format!("{NOT_AGAIN} {MISSING}")));
        }
        let asked = self
            .questions
            .ask_credential(&describe(profile), &client.agent, &client.key, stop)
            .await;
        let given = match asked {
            Ok(given) => given,
            Err(reason) => {
                self.escalation.silence(&client.key, subject);
                return Err(Refusal(format!("{MISSING} {reason}")));
            }
        };
        // Never save a secret on a server that moved while the box was open.
        self.still_released(client, profile, mode, permissions::SSH_EXEC)?;
        let mut vault = self.vault()?;
        let mut full = vault.profile_by_id(&profile.id)?;
        if !lacking(&vault, &full)? {
            return Ok(());
        }
        // An empty keychain entry would still win over what is saved here.
        full.keychain_id = None;
        match given {
            Given::Password(password) => full.password = Some(password),
            Given::Key { key, passphrase } => {
                full.private_key = Some(key);
                full.password = passphrase;
            }
        }
        vault.connection_save(full)?;
        drop(vault);
        self.changes.fetch_add(1, Ordering::Relaxed);
        self.journal
            .info(format!("The user added a credential to {}", profile.name));
        Ok(())
    }
}
