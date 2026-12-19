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

        // Cinto e suspensorio: se depois de juntar o destino nao esta mais
        // dentro da pasta escolhida, o nome passou por `safe_name` e ainda
        // assim mudou de lugar.
        if target.parent() != Some(into) {
            return Err(anyhow!(
                "Nome de arquivo remoto que nao da para salvar aqui"
            ));
        }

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

    /// Renomeia ou move: no SFTP é a mesma operação.
    ///
    /// Um nome sem barra é renomear dentro da pasta atual; um caminho com
    /// barra é mover. Quem decide é o que o usuário digitou, e não dois
    /// comandos diferentes na interface para a mesma chamada.
    pub fn sftp_rename(&self, session_id: &str, from: &str, to: &str) -> Result<String> {
        refuse_relative(from)?;
        let to = to.trim();
        if to.is_empty() || to == "." || to == ".." {
            return Err(anyhow!("Nome de destino invalido"));
        }

        let target = if to.contains('/') {
            to.to_string()
        } else {
            join_remote(&Backend::sftp_parent(from), to)
        };

        if target == from {
            return Ok(target);
        }

        let session = self.sftp_session(session_id)?;
        let origin = from.to_string();
        let destination = target.clone();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;

            // O RENAME do SFTP v3 falha se o destino existir, e isso é o que
            // queremos: sobrescrever por engano ao renomear não tem desfazer.
            if sftp.try_exists(destination.clone()).await.unwrap_or(false) {
                return Err(anyhow!("Ja existe algo com esse nome"));
            }

            sftp.rename(origin, destination).await?;
            Ok::<(), anyhow::Error>(())
        })?;

        Ok(target)
    }

    /// Troca as permissões de um arquivo ou pasta.
    pub fn sftp_chmod(&self, session_id: &str, path: &str, mode: u32) -> Result<()> {
        refuse_relative(path)?;
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();
        let bits = mode & 0o7777;

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;

            // Só as permissões vão no pedido. Mandar a estrutura inteira
            // reescreveria dono, grupo e datas com o que estiver nela.
            let attrs = russh_sftp::protocol::FileAttributes {
                permissions: Some(bits),
                ..Default::default()
            };
            sftp.set_metadata(target, attrs).await?;
            Ok::<(), anyhow::Error>(())
        })
    }

    /// Apaga um arquivo ou uma pasta vazia.
    ///
    /// Pasta só se estiver vazia, de propósito: apagar recursivamente por
    /// engano em `/` não tem desfazer, e o servidor é que diz não.
    pub fn sftp_remove(&self, session_id: &str, path: &str, is_dir: bool) -> Result<()> {
        refuse_relative(path)?;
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
///
/// Quem escolhe este nome é o servidor, e o destino é uma pasta do usuário.
/// Recusar só `..` não basta no Windows: `Path::join` com `C:mau.dll` descarta
/// a base inteira e grava no diretório corrente daquele drive, `nome.txt:x`
/// abre um fluxo alternativo, e `NUL` aceita os bytes e os joga fora — o
/// download diria "pronto" sem ter escrito nada.
fn safe_name(remote_path: &str) -> Result<String> {
    let name = remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();

    let refused = name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        || is_reserved(name);

    if refused {
        return Err(anyhow!(
            "Nome de arquivo remoto que nao da para salvar aqui"
        ));
    }

    Ok(name.to_string())
}

/// Nomes que o Windows reserva, com ou sem extensão.
fn is_reserved(name: &str) -> bool {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let stem = name.split('.').next().unwrap_or(name);
    RESERVED.iter().any(|bad| stem.eq_ignore_ascii_case(bad))
}

/// Recusa um caminho que não aponta para um item de verdade.
///
/// `.` e `..` chegam da própria lista, e o servidor os resolve contra o
/// diretório inicial, não contra a pasta mostrada: um `chmod` em `..` cairia
/// no pai da home, que para quem entra como root é `/`. A interface já evita
/// oferecer isso, mas a recusa mora aqui porque é aqui que o estrago seria
/// feito.
fn refuse_relative(path: &str) -> Result<()> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(anyhow!("Esse caminho nao aponta para um arquivo ou pasta"));
    }
    Ok(())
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

    /// Nomes que o servidor pode mandar e que escapariam da pasta escolhida.
    #[test]
    fn a_hostile_remote_name_never_leaves_the_chosen_folder() {
        // `Path::join` descarta a base inteira diante de um prefixo de drive.
        assert!(safe_name("/tmp/C:mau.dll").is_err());
        // Fluxo alternativo de dados: escreve escondido dentro de outro nome.
        assert!(safe_name("/tmp/notas.txt:oculto").is_err());
        // Aceita os bytes e os joga fora: o download diria "pronto" a toa.
        assert!(safe_name("/tmp/NUL").is_err());
        assert!(safe_name("/tmp/nul.txt").is_err());
        assert!(safe_name("/tmp/COM1").is_err());
        // Ponto e espaco no fim o Windows corta em silencio.
        assert!(safe_name("/tmp/arquivo.").is_err());
        assert!(safe_name("/tmp/arquivo ").is_err());
        // Caractere de controle no meio do nome.
    }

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
