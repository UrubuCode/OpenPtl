//! Navegação remota por SFTP, sobre uma sessão já aberta.
//!
//! Canal novo na MESMA conexão do shell: um painel de arquivos não custa
//! outro handshake nem outra autenticação.

use anyhow::{anyhow, Result};

use super::sessions::SessionState;
use super::Backend;
use crate::libs::ssh::SshSession;

/// Uma entrada do diretório remoto, como a interface precisa dela.
pub struct RemoteEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_at: String,
    /// Bits de permissao, so os 12 de baixo: o resto diz o tipo da entrada.
    pub mode: u32,
}

impl Backend {
    /// A sessão SSH viva de um id, pronta para abrir um canal SFTP.
    ///
    /// Compartilhada entre listar e transferir: cada operação abrindo a sua
    /// própria busca faria os estados divergirem no dia em que um deles mudar.
    pub(crate) fn sftp_session(&self, session_id: &str) -> Result<std::sync::Arc<SshSession>> {
        let sessions = self
            .sessions
            .lock()
            .map_err(|_| anyhow!("Estado das sessoes ficou inconsistente"))?;
        let open = sessions
            .get(session_id)
            .ok_or_else(|| anyhow!("Sessao nao esta aberta"))?;
        match &open.state {
            SessionState::Open(live) => Ok(std::sync::Arc::clone(&live.session)),
            SessionState::Browsing(session) => Ok(std::sync::Arc::clone(session)),
            SessionState::Connecting => Err(anyhow!("A conexao ainda esta abrindo")),
            SessionState::AwaitingHost(_) => {
                Err(anyhow!("Confirme a chave do host antes de navegar"))
            }
            SessionState::Failed(reason) => Err(anyhow!("{}", reason)),
        }
    }
}

impl Backend {
    /// Lista um diretório remoto pela sessão aberta.
    ///
    /// Usa a MESMA conexão do shell: um canal novo, não uma conexão nova. Sem
    /// isso cada painel de arquivos custaria outro handshake e outra
    /// autenticação.
    pub fn sftp_list(&self, session_id: &str, path: &str) -> Result<(String, Vec<RemoteEntry>)> {
        let session = self.sftp_session(session_id)?;

        let requested = if path.trim().is_empty() {
            ".".to_string()
        } else {
            path.to_string()
        };

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            // O caminho canonico vem do servidor, e nao e deduzido das entradas:
            // numa pasta vazia nao ha entrada de onde deduzir, e a barra mostrava
            // "." enquanto subir levava para a raiz em vez do pai real.
            let canonical = sftp.canonicalize(&requested).await?.to_string();

            let mut out = Vec::new();
            for entry in sftp.read_dir(&canonical).await? {
                let name = entry.file_name();
                if name == "." || name == ".." {
                    continue;
                }

                let joined = if canonical.ends_with('/') {
                    format!("{}{}", canonical, name)
                } else {
                    format!("{}/{}", canonical, name)
                };

                out.push(RemoteEntry {
                    name,
                    path: joined,
                    is_dir: entry.file_type().is_dir(),
                    size: entry.metadata().size.unwrap_or(0),
                    mode: entry.metadata().permissions.unwrap_or(0) & 0o7777,
                    modified_at: entry
                        .metadata()
                        .modified()
                        .ok()
                        .and_then(|time| {
                            time.duration_since(std::time::UNIX_EPOCH)
                                .ok()
                                .map(|elapsed| elapsed.as_secs() as i64)
                        })
                        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
                        // Hora local: o servidor manda UTC, e o usuario le a
                        // data no fuso dele. No Brasil davam tres horas de
                        // diferenca em toda linha da tabela.
                        .map(|moment| {
                            moment
                                .with_timezone(&chrono::Local)
                                .format("%d/%m/%Y %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default(),
                });
            }

            // Pastas antes de arquivos; dentro de cada grupo, ordem alfabetica que
            // ignora maiuscula: por bytes, `Zebra` vinha antes de `abacate`.
            out.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    .then_with(|| a.name.cmp(&b.name))
            });
            Ok((canonical, out))
        })
    }

    /// O diretório pai de um caminho remoto.
    pub fn sftp_parent(path: &str) -> String {
        match path.trim_end_matches('/').rfind('/') {
            Some(0) | None => "/".to_string(),
            Some(cut) => path[..cut].to_string(),
        }
    }
}
