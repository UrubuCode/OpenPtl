//! Ler e gravar um arquivo remoto como texto, para o editor.
//!
//! Separado de `sftp_ops.rs`, que transfere: lá o conteúdo passa em pedaços
//! e nunca inteiro na memória; aqui ele precisa estar inteiro, porque é isso
//! que se edita. É justamente por isso que há um teto.

use anyhow::{anyhow, Result};

use super::Backend;

/// O maior arquivo que o editor abre.
///
/// Dois mebibytes. O editor carrega tudo na memória e refaz o realce do
/// arquivo inteiro a cada tecla: num `access.log` de um gigabyte isso não
/// fica lento, fica inutilizável, e o usuário descobriria travando a janela.
/// Recusar com um motivo é melhor do que aceitar e falhar.
pub const EDITOR_MAX_BYTES: u64 = 2 * 1024 * 1024;

impl Backend {
    /// Lê um arquivo remoto como texto.
    pub fn sftp_read_text(&self, session_id: &str, path: &str) -> Result<String> {
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();

        let bytes = self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;

            // O tamanho é conferido ANTES de ler: perguntar depois seria ler
            // o gigabyte para então dizer que ele era grande demais.
            if let Ok(meta) = sftp.metadata(target.clone()).await {
                if meta.size.unwrap_or(0) > EDITOR_MAX_BYTES {
                    return Err(anyhow!(
                        "Arquivo grande demais para o editor (limite de 2 MiB)"
                    ));
                }
            }

            Ok::<Vec<u8>, anyhow::Error>(sftp.read(target).await?)
        })?;

        // Texto que não é UTF-8 é recusado em vez de ser remendado: salvar um
        // arquivo depois de trocar os bytes ilegíveis por `?` destruiria
        // silenciosamente a parte que o editor não soube ler.
        String::from_utf8(bytes)
            .map_err(|_| anyhow!("Este arquivo nao e texto UTF-8; o editor nao abre binario"))
    }

    /// Grava o texto de volta no arquivo remoto.
    pub fn sftp_write_text(&self, session_id: &str, path: &str, contents: &str) -> Result<()> {
        let session = self.sftp_session(session_id)?;
        let target = path.to_string();
        let bytes = contents.as_bytes().to_vec();

        self.runtime.block_on(async move {
            let sftp = session.open_sftp().await?;
            sftp.write(target, &bytes).await?;
            Ok(())
        })
    }
}
