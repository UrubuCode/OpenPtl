//! Provar ao servidor quem está entrando.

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
    let trying = |with: &str| report(Stage::Enter, format!("Entrando como {username} com {with}"));
    let mut refusal = "O servidor recusou o usuário ou a credencial".to_string();
    let answer = match credential {
        Credential::Password(secret) => {
            trying("senha");
            handle
                .authenticate_password(username, secret.expose())
                .await
                .map_err(|error| anyhow!("Falha na autenticação por senha: {}", error))?
        }
        Credential::PrivateKey {
            key,
            passphrase,
            public,
        } => {
            // A chave vem do cofre, em memória: nenhum caminho em disco.
            let decoded = russh::keys::decode_secret_key(
                key.expose(),
                passphrase.as_ref().map(|value| value.expose()),
            )
            .map_err(|error| anyhow!("Chave privada inválida ou frase errada: {}", error))?;

            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|error| anyhow!("Falha ao negociar hash: {}", error))?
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
                    Some(problem) => report(Stage::Enter, problem.clone()),
                    None => {
                        trying("certificado");
                        let asking = handle.authenticate_openssh_cert(username, key.clone(), found);
                        let answer = asking.await.map_err(|error| {
                            anyhow!("Falha na autenticação por certificado: {}", error)
                        })?;
                        entered = Some(answer).filter(|answer| answer.success());
                    }
                }
                refusal = problem
                    .unwrap_or_else(|| "O servidor recusou o certificado e a chave".to_string());
            }
            // Sem certificado que sirva, a chave ainda pode estar autorizada
            // sozinha.
            match entered {
                Some(answer) => answer,
                None => {
                    trying("chave SSH");
                    handle
                        .authenticate_publickey(username, key)
                        .await
                        .map_err(|error| anyhow!("Falha na autenticação por chave: {}", error))?
                }
            }
        }
    };
    match answer {
        AuthResult::Success => {
            report(Stage::Enter, "Acesso aceito".into());
            Ok(())
        }
        AuthResult::Failure {
            remaining_methods, ..
        } => {
            let names: Vec<_> = remaining_methods.iter().map(name).collect();
            if !names.is_empty() {
                let text = format!("O servidor aceita: {}", names.join(", "));
                report(Stage::Enter, text);
            }
            Err(anyhow!(refusal))
        }
    }
}

fn name(method: &MethodKind) -> &'static str {
    match method {
        MethodKind::Password => "senha",
        MethodKind::PublicKey => "chave SSH",
        MethodKind::KeyboardInteractive => "perguntas na tela",
        other => other.into(),
    }
}
