//! Proving to the server who is signing in.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use russh::client::{AuthResult, Handle, Handler, KeyboardInteractiveAuthResponse};
use russh::keys::agent::client::AgentClient;
use russh::keys::agent::AgentIdentity;
use russh::MethodKind;

use super::certificate;
use super::progress::{Report, Said, Stage};
use super::Credential;
use crate::libs::models::ConnectionOptions;

/// Round trips of questions a server may ask before we stop answering.
const KEYBOARD_ROUNDS: usize = 5;

pub(super) async fn enter<H: Handler>(
    handle: &mut Handle<H>,
    username: &str,
    credential: Credential,
    options: &ConnectionOptions,
    report: Report<'_>,
) -> Result<()> {
    let trying = |said: Said| report(Stage::Enter, said);
    let mut refusal = "The server refused the user or the credential".to_string();
    // The agent goes first, as in OpenSSH. A missing or empty agent is an
    // absence, not an error: the credential below still gets its turn.
    if options.use_agent && try_agent(handle, username, report).await {
        report(Stage::Enter, Said::tr("Access granted"));
        return Ok(());
    }

    let answer = match credential {
        Credential::Password(secret) => {
            trying(Said::tr_args(
                "Signing in as {} with a password",
                &[&username],
            ));
            let answer = handle
                .authenticate_password(username, secret.expose())
                .await
                .map_err(|error| anyhow!("Password authentication failed: {}", error))?;
            match answer {
                AuthResult::Failure {
                    ref remaining_methods,
                    ..
                } if remaining_methods.contains(&MethodKind::KeyboardInteractive) => {
                    trying(Said::tr_args(
                        "Signing in as {} by answering the server's questions",
                        &[&username],
                    ));
                    keyboard_interactive(handle, username, secret.expose()).await?
                }
                other => other,
            }
        }
        Credential::PrivateKey {
            key,
            passphrase,
            public,
        } => {
            // The key comes from the vault, in memory: no path on disk.
            let decoded = russh::keys::decode_secret_key(
                key.expose(),
                passphrase.as_ref().map(|value| value.expose()),
            )
            .map_err(|error| anyhow!("Invalid private key or wrong passphrase: {}", error))?;

            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|error| anyhow!("Failed to negotiate the hash: {}", error))?
                .flatten();

            let certificate = public.as_deref().map(certificate::read).transpose()?;
            let certificate = certificate.flatten();
            let problem = certificate
                .as_ref()
                .and_then(|found| certificate::problem(found, &decoded));
            let key = russh::keys::PrivateKeyWithHashAlg::new(Arc::new(decoded), hash);
            let mut entered = None;
            if let Some(found) = certificate {
                match &problem {
                    Some(problem) => report(
                        Stage::Enter,
                        Said {
                            logged: problem.plain(),
                            shown: problem.shown(),
                        },
                    ),
                    None => {
                        trying(Said::tr_args(
                            "Signing in as {} with a certificate",
                            &[&username],
                        ));
                        let asking = handle.authenticate_openssh_cert(username, key.clone(), found);
                        let answer = asking.await.map_err(|error| {
                            anyhow!("Certificate authentication failed: {}", error)
                        })?;
                        entered = Some(answer).filter(|answer| answer.success());
                    }
                }
                refusal = problem.map_or_else(
                    || "The server refused the certificate and the key".to_string(),
                    |problem| problem.plain(),
                );
            }
            // With no usable certificate, the key may still be authorized on its
            // own.
            match entered {
                Some(answer) => answer,
                None => {
                    trying(Said::tr_args(
                        "Signing in as {} with an SSH key",
                        &[&username],
                    ));
                    handle
                        .authenticate_publickey(username, key)
                        .await
                        .map_err(|error| anyhow!("Key authentication failed: {}", error))?
                }
            }
        }
    };
    match answer {
        AuthResult::Success => {
            report(Stage::Enter, Said::tr("Access granted"));
            Ok(())
        }
        AuthResult::Failure {
            remaining_methods, ..
        } => {
            let names: Vec<_> = remaining_methods.iter().map(name).collect();
            if !names.is_empty() {
                let text = Said::tr_args("The server accepts: {}", &[&names.join(", ")]);
                report(Stage::Enter, text);
            }
            Err(anyhow!(refusal))
        }
    }
}

fn name(method: &MethodKind) -> String {
    match method {
        MethodKind::Password => crate::lang::tr("password"),
        MethodKind::PublicKey => crate::lang::tr("SSH key"),
        MethodKind::KeyboardInteractive => crate::lang::tr("on-screen questions"),
        other => {
            let text: &'static str = other.into();
            text.to_string()
        }
    }
}

/// Answers the server's questions with the stored password.
///
/// Every prompt gets the password, whatever it says: a server that also asks
/// for a code simply refuses, and the refusal is reported. The text of a
/// prompt is never logged — it is whatever the server chose to write.
async fn keyboard_interactive<H: Handler>(
    handle: &mut Handle<H>,
    username: &str,
    password: &str,
) -> Result<AuthResult> {
    let failed = |error: russh::Error| anyhow!("Authentication by questions failed: {}", error);
    let mut reply = handle
        .authenticate_keyboard_interactive_start(username, None)
        .await
        .map_err(failed)?;
    for _ in 0..KEYBOARD_ROUNDS {
        match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(AuthResult::Success),
            KeyboardInteractiveAuthResponse::Failure {
                remaining_methods,
                partial_success,
            } => {
                return Ok(AuthResult::Failure {
                    remaining_methods,
                    partial_success,
                })
            }
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                let answers = prompts.iter().map(|_| password.to_string()).collect();
                reply = handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await
                    .map_err(failed)?;
            }
        }
    }
    Err(anyhow!("The server kept asking questions"))
}

/// Offers each key of the system's SSH agent. True when one was accepted.
async fn try_agent<H: Handler>(handle: &mut Handle<H>, username: &str, report: Report<'_>) -> bool {
    let Some(mut agent) = connect_agent().await else {
        report(Stage::Enter, Said::tr("No SSH agent is running"));
        return false;
    };
    let identities = match agent.request_identities().await {
        Ok(found) if !found.is_empty() => found,
        _ => {
            report(Stage::Enter, Said::tr("The SSH agent holds no keys"));
            return false;
        }
    };
    report(
        Stage::Enter,
        Said::tr_args("Signing in as {} with the SSH agent", &[&username]),
    );
    let hash = handle
        .best_supported_rsa_hash()
        .await
        .ok()
        .flatten()
        .flatten();
    for identity in identities {
        let tried = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                handle
                    .authenticate_publickey_with(username, key, hash, &mut agent)
                    .await
            }
            AgentIdentity::Certificate { certificate, .. } => {
                handle
                    .authenticate_certificate_with(username, certificate, hash, &mut agent)
                    .await
            }
        };
        // A key the agent cannot sign with, or the server declines, is one
        // key lost, not the end of the attempt.
        if matches!(tried, Ok(AuthResult::Success)) {
            return true;
        }
    }
    report(
        Stage::Enter,
        Said::tr("The server accepted none of the agent's keys"),
    );
    false
}

type Agent = AgentClient<Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin>>;

/// The agent the platform's own `ssh` would use.
#[cfg(windows)]
async fn connect_agent() -> Option<Agent> {
    const PIPE: &str = r"\\.\pipe\openssh-ssh-agent";
    if let Ok(client) = AgentClient::connect_named_pipe(PIPE).await {
        return Some(client.dynamic());
    }
    // PuTTY's agent, which many Windows users run instead.
    AgentClient::connect_pageant()
        .await
        .ok()
        .map(|c| c.dynamic())
}

#[cfg(unix)]
async fn connect_agent() -> Option<Agent> {
    AgentClient::connect_env().await.ok().map(|c| c.dynamic())
}
