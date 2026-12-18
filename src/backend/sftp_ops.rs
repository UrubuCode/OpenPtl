//! Transferência e manutenção de arquivos remotos, sobre a sessão aberta.
//!
//! Separado de `sftp.rs` porque listar é leitura e isto escreve: apagar e
//! sobrescrever merecem ficar onde se vê os dois juntos.
//!
//! Tudo passa por `tokio::io::copy`, nunca por ler o arquivo inteiro na
//! memória: um `.tar` de alguns gigabytes derrubaria a aplicação, e o cofre
//! que ela protege cai junto.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use tokio::io::copy;

use super::Backend;

impl Backend {
    /// Baixa um arquivo remoto para uma pasta local, devolvendo o destino.
    ///
    /// O nome vem do caminho remoto, mas é usado só como nome: um servidor
    /// hostil que responda `../../.ssh/authorized_keys` escreveria fora da
    /// pasta escolhida.
    pub fn sftp_download(
        &self,
        session_id: &str,
        remote_path: &str,
        into: &Path,
    ) -> Result<PathBuf> {
        let name = safe_name(remote_path)?;
        let target = into.join(&name);
        let session = self.sftp_session(session_id)?;
        let remote = remote_path.to_string();
        let destination = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            let mut source = sftp.open(remote).await?;
            let mut file = tokio::fs::File::create(&destination)
                .await
                .with_context(|| format!("Nao consegui criar {}", destination.display()))?;
            copy(&mut source, &mut file).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Envia um arquivo local para o diretório remoto aberto.
    pub fn sftp_upload(&self, session_id: &str, local: &Path, remote_dir: &str) -> Result<String> {
        let name = local
            .file_name()
            .and_then(|part| part.to_str())
            .ok_or_else(|| anyhow!("Caminho local sem nome de arquivo"))?
            .to_string();
        let target = join_remote(remote_dir, &name);
        let session = self.sftp_session(session_id)?;
        let source = local.to_path_buf();
        let destination = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            let mut file = tokio::fs::File::open(&source)
                .await
                .with_context(|| format!("Nao consegui abrir {}", source.display()))?;
            let mut remote = sftp.create(destination).await?;
            copy(&mut file, &mut remote).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Cria uma pasta dentro do diretório remoto aberto.
    pub fn sftp_mkdir(&self, session_id: &str, remote_dir: &str, name: &str) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return Err(anyhow!("Nome de pasta invalido"));
        }

        let target = join_remote(remote_dir, name);
        let session = self.sftp_session(session_id)?;
        let path = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            sftp.create_dir(path).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Apaga um arquivo ou uma pasta vazia.
    ///
    /// Pasta só se estiver vazia, de propósito: apagar recursivamente por
    /// engano em `/` não tem desfazer, e o servidor é que diz não.
    pub fn sftp_remove(&self, session_id: &str, path: &str, is_dir: bool) -> Result<()> {
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            if is_dir {
                sftp.remove_dir(target).await?;
            } else {
                sftp.remove_file(target).await?;
            }
            Ok::<(), anyhow::Error>(())
        })
    }
}

/// O último segmento de um caminho remoto, recusado se não for um nome.
fn safe_name(remote_path: &str) -> Result<String> {
    let name = remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();

    if name.is_empty() || name == "." || name == ".." || name.contains('\\') {
        return Err(anyhow!("Caminho remoto sem nome de arquivo"));
    }

    Ok(name.to_string())
}

/// Junta diretório e nome sem duplicar a barra.
fn join_remote(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{}{}", dir, name)
    } else {
        format!("{}/{}", dir, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_is_not_a_name_is_refused() {
        assert!(safe_name("/").is_err());
        assert!(safe_name("..").is_err());
        assert!(safe_name(".").is_err());
        assert!(safe_name("").is_err());
        assert!(safe_name("c:\\\\win").is_err());
    }

    #[test]
    fn only_the_last_segment_becomes_the_local_name() {
        assert_eq!(safe_name("/var/log/syslog").unwrap(), "syslog");
        assert_eq!(safe_name("../../etc/shadow").unwrap(), "shadow");
    }

    #[test]
    fn joining_never_doubles_the_slash() {
        assert_eq!(join_remote("/home/dani", "a.txt"), "/home/dani/a.txt");
        assert_eq!(join_remote("/", "a.txt"), "/a.txt");
    }
}
