//! Sessão SSH: handshake, verificação de host e autenticação.
//!
//! A verificação da chave de host acontece DENTRO do handler, contra a lista
//! decifrada que o chamador entrega — não há arquivo `known_hosts` em lugar
//! nenhum deste caminho.
//!
//! Host desconhecido ou com chave trocada derruba o handshake e devolve
//! `ConnectError::HostNotTrusted`, que carrega o que a interface precisa para
//! pedir a confirmação. O usuário confirma, o registro vai para o cofre, e a
//! conexão é tentada de novo. Segurar o handshake aberto esperando a resposta
//! seria mais parecido com o OpenSSH, mas exigiria um encontro assíncrono entre
//! o handler e a interface para ganhar pouco: a reconexão custa um handshake.

use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use russh::client::{self, Handle};
use russh::keys::{Algorithm, PublicKey};
use russh::Disconnect;

use super::certificate;
use super::verify::{preferred_key_types, verify_host_key, HostVerdict};
use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::SecretString;

/// Um host que precisa da confirmação do usuário.
///
/// `changed` separa "nunca vi este servidor" de "este servidor tinha outra
/// chave", que a interface tem obrigação de mostrar de formas diferentes.
#[derive(Debug)]
pub struct UntrustedHost {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint: String,
    pub known_fingerprint: Option<String>,
    pub changed: bool,
    /// A chave apresentada, pronta para virar registro se o usuário aceitar.
    pub presented: TrustedHost,
}

/// Por que a conexão não foi adiante.
///
/// A variante do host vai em `Box`: ela é a maior de longe, e o caminho feliz
/// não deve pagar o tamanho do caso de erro.
#[derive(Debug)]
pub enum ConnectError {
    HostNotTrusted(Box<UntrustedHost>),
    /// A chave está marcada como revogada. Não se pergunta nada.
    HostRevoked {
        host: String,
    },
    /// Rede, autenticação, ou qualquer outra.
    Failed(anyhow::Error),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::HostNotTrusted(detail) => {
                if detail.changed {
                    write!(f, "A chave de {} mudou", detail.host)
                } else {
                    write!(f, "Host {} ainda nao confirmado", detail.host)
                }
            }
            ConnectError::HostRevoked { host, .. } => {
                write!(f, "A chave de {} esta revogada", host)
            }
            ConnectError::Failed(error) => write!(f, "{}", error),
        }
    }
}

impl From<anyhow::Error> for ConnectError {
    fn from(error: anyhow::Error) -> Self {
        ConnectError::Failed(error)
    }
}

/// O que o handler decidiu sobre a chave do servidor.
///
/// Fica fora do handler porque ele é consumido pelo `connect`: o veredito
/// precisa sobreviver ao fim do handshake para virar erro com contexto.
#[derive(Debug, Default)]
struct HostOutcome {
    verdict: Option<HostVerdict>,
    presented: Option<PublicKey>,
}

struct SessionHandler {
    hosts: Vec<TrustedHost>,
    host: String,
    port: u16,
    outcome: Arc<std::sync::Mutex<HostOutcome>>,
}

impl client::Handler for SessionHandler {
    type Error = russh::Error;

    /// O russh já conferiu a assinatura da troca de chave quando chega aqui: a
    /// pergunta é só se ESTA chave é de quem dizemos querer falar.
    async fn check_server_key(
        &mut self,
        server_public_key: &russh::keys::PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        // Certificado de host e chave crua sao coisas diferentes, e aceitar um
        // certificado como se fosse chave ja foi vulnerabilidade no russh. Aqui
        // so a chave crua e considerada; certificado ainda nao e suportado.
        let russh::keys::PublicKeyOrCertificate::PublicKey {
            key: server_public_key,
            ..
        } = server_public_key
        else {
            return Ok(false);
        };

        let verdict = verify_host_key(&self.hosts, &self.host, self.port, server_public_key);
        let trusted = matches!(verdict, HostVerdict::Trusted);

        if let Ok(mut slot) = self.outcome.lock() {
            slot.verdict = Some(verdict);
            slot.presented = Some(server_public_key.clone());
        }

        Ok(trusted)
    }
}

/// Uma sessão viva.
pub struct SshSession {
    handle: Handle<SessionHandler>,
}

/// Como autenticar.
pub enum Credential {
    Password(SecretString),
    /// Chave privada em texto, como vem do cofre, com a passphrase se houver.
    PrivateKey {
        key: SecretString,
        passphrase: Option<SecretString>,
        /// A chave pública, que pode ser um certificado.
        public: Option<String>,
    },
}

impl SshSession {
    /// Abre a conexão, verifica o host e autentica.
    pub async fn connect(
        host: &str,
        port: u16,
        username: &str,
        credential: Credential,
        hosts: &[TrustedHost],
    ) -> std::result::Result<Self, ConnectError> {
        let mut preferred = russh::Preferred::DEFAULT;

        // Oferece primeiro os tipos de chave que o cofre já conhece para este
        // destino. Sem isso, um servidor conhecido pela ed25519 pode negociar
        // ecdsa e o usuário ver "host desconhecido" com a chave conferindo.
        let known_types = preferred_key_types(hosts, host, port);
        if !known_types.is_empty() {
            let mut ordered: Vec<Algorithm> = Vec::new();
            for name in &known_types {
                if let Ok(algorithm) = name.parse::<Algorithm>() {
                    ordered.push(algorithm);
                }
            }
            for algorithm in preferred.key.iter() {
                if !ordered.contains(algorithm) {
                    ordered.push(algorithm.clone());
                }
            }
            preferred.key = std::borrow::Cow::Owned(ordered);
        }

        let config = Arc::new(client::Config {
            preferred,
            ..client::Config::default()
        });

        let outcome = Arc::new(std::sync::Mutex::new(HostOutcome::default()));
        let handler = SessionHandler {
            hosts: hosts.to_vec(),
            host: host.to_string(),
            port,
            outcome: Arc::clone(&outcome),
        };

        let connected = client::connect(config, (host, port), handler).await;

        // O veredito importa mais que o erro: um handshake recusado por host
        // desconhecido não é falha de rede, e a interface precisa da diferença.
        let verdict = outcome.lock().ok().and_then(|slot| slot.verdict.clone());
        let presented = outcome.lock().ok().and_then(|slot| slot.presented.clone());

        match verdict {
            Some(HostVerdict::Revoked { .. }) => {
                return Err(ConnectError::HostRevoked {
                    host: host.to_string(),
                })
            }
            Some(HostVerdict::Unknown { fingerprint })
            | Some(HostVerdict::Changed { fingerprint, .. })
                if presented.is_some() =>
            {
                let key = presented.expect("presente por guarda");
                let known_fingerprint = match outcome.lock().ok().and_then(|s| s.verdict.clone()) {
                    Some(HostVerdict::Changed {
                        known_fingerprint, ..
                    }) => Some(known_fingerprint),
                    _ => None,
                };
                return Err(ConnectError::HostNotTrusted(Box::new(UntrustedHost {
                    host: host.to_string(),
                    port,
                    key_type: key.algorithm().to_string(),
                    fingerprint,
                    changed: known_fingerprint.is_some(),
                    known_fingerprint,
                    presented: super::verify::trusted_from(host, port, &key),
                })));
            }
            _ => {}
        }

        let mut handle = connected
            .map_err(|error| ConnectError::Failed(anyhow!("Falha ao conectar: {}", error)))?;

        let mut refusal = "Servidor recusou as credenciais".to_string();
        let authenticated = match credential {
            Credential::Password(secret) => handle
                .authenticate_password(username, secret.expose())
                .await
                .map_err(|error| anyhow!("Falha na autenticacao por senha: {}", error))?,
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
                .map_err(|error| anyhow!("Chave privada invalida: {}", error))?;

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
                    if problem.is_none() {
                        let trying = handle.authenticate_openssh_cert(username, key.clone(), found);
                        let answer = trying.await.map_err(|error| {
                            anyhow!("Falha na autenticacao por certificado: {}", error)
                        })?;
                        entered = Some(answer).filter(|answer| answer.success());
                    }
                    refusal = problem.unwrap_or_else(|| {
                        "O servidor recusou o certificado e a chave".to_string()
                    });
                }
                // Sem certificado que sirva, a chave ainda pode estar
                // autorizada sozinha.
                match entered {
                    Some(answer) => answer,
                    None => handle
                        .authenticate_publickey(username, key)
                        .await
                        .map_err(|error| anyhow!("Falha na autenticacao por chave: {}", error))?,
                }
            }
        };

        if !authenticated.success() {
            return Err(ConnectError::Failed(anyhow!(refusal)));
        }

        Ok(Self { handle })
    }

    pub(super) async fn open_channel(&self) -> Result<russh::Channel<client::Msg>> {
        let opened = self.handle.channel_open_session().await;
        opened.context("Falha ao abrir canal de sessao")
    }

    /// Abre um shell com PTY remoto.
    ///
    /// O PTY é do lado do servidor, pedido pelo canal: numa sessão SSH não há
    /// PTY local nenhum para criar.
    pub async fn open_shell(&self, cols: u32, rows: u32) -> Result<russh::Channel<client::Msg>> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("Falha ao abrir canal de sessao")?;

        channel
            .request_pty(false, "xterm-256color", cols, rows, 0, 0, &[])
            .await
            .context("Falha ao pedir PTY remoto")?;
        channel
            .request_shell(true)
            .await
            .context("Falha ao abrir shell")?;

        Ok(channel)
    }

    /// Abre o subsistema SFTP sobre a MESMA conexão.
    pub async fn open_sftp(&self) -> Result<russh_sftp::client::SftpSession> {
        let channel = self
            .handle
            .channel_open_session()
            .await
            .context("Falha ao abrir canal para SFTP")?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .context("Servidor nao aceitou o subsistema SFTP")?;

        russh_sftp::client::SftpSession::new(channel.into_stream())
            .await
            .context("Falha ao iniciar sessao SFTP")
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    pub async fn disconnect(&self) {
        let _ = self
            .handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
    }
}
