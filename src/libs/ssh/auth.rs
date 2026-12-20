//! Proving to the server who is signing in.

use std::sync::Arc;

use anyhow::{anyhow, Result};
use russh::client::{AuthResult, Handle, Handler};
use russh::MethodKind;

use super::certificate;
use super::progress::{Report, Stage};
use super::Credential;

pub(super) async fn enter<H: Handler>(
    handle: &mut Handle<H>,
    username: &str,
    credential: Credential,
    report: Report<'_>,
) -> Result<()> {
    let trying = |text: String| report(Stage::Enter, text);
    let mut refusal = "The server refused the user or the credential".to_string();
    let answer = match credential {
        Credential::Password(secret) => {
            trying(crate::lang::tr_args(
                "Signing in as {} with a password",
                &[&username],
            ));
            handle
                .authenticate_password(username, secret.expose())
                .await
                .map_err(|error| anyhow!("Password authentication failed: {}", error))?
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
                    Some(problem) => report(Stage::Enter, problem.shown()),
                    None => {
                        trying(crate::lang::tr_args(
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
                    trying(crate::lang::tr_args(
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
            report(Stage::Enter, crate::lang::tr("Access granted"));
            Ok(())
        }
        AuthResult::Failure {
            remaining_methods, ..
        } => {
            let names: Vec<_> = remaining_methods.iter().map(name).collect();
            if !names.is_empty() {
                let text = crate::lang::tr_args("The server accepts: {}", &[&names.join(", ")]);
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
