//! Sessão de sincronia: a prova de posse de um cofre destrancado.
//!
//! Separado de `mutations` porque é outro assunto — e porque aquele arquivo
//! passou do limite de 500 linhas.

use super::*;
use crate::libs::mutations::RemoteHeader;

impl VaultManager {
    /// Abre uma sessão de sincronia, provando posse deste cofre destrancado.
    ///
    /// A rede nunca roda com o cadeado na mão: a fachada pega a sessão, solta
    /// o cadeado e só volta a ele para aplicar o resultado — mas agora toda
    /// volta passa por `authorize`.
    pub fn begin_sync(&self) -> Result<SyncSession> {
        let guard = self
            .runtime
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("Cofre trancado"))?;

        Ok(SyncSession {
            id: guard.id,
            vault_id: self.vault_id(),
            key: self.remote_object_key()?,
            header: self.remote_header()?,
            cancel: guard.token(),
        })
    }

    /// Onde a sincronia parou: o que já foi visto e qual é a base.
    pub fn sync_cursor(&self, session: &SyncSession) -> Result<SyncCursor> {
        self.authorize(session)?;
        let store = self.read_mutation_store()?;
        Ok(SyncCursor {
            seen: store.applied_files.clone(),
            base_snapshot: store.base_snapshot,
        })
    }

    /// Cancela a rodada em voo sem trancar o cofre.
    ///
    /// Troca o guarda por um novo: o token antigo e cancelado, derrubando a
    /// rodada, e a proxima rodada comeca com um token limpo. A versao anterior
    /// usava uma bandeira global que `fetch_remote` nunca limpava, entao depois
    /// de um cancelamento toda rodada com algo a baixar morria.
    pub fn cancel_sync(&mut self) {
        if self.runtime.session.is_some() {
            self.runtime.session = Some(SessionGuard::new());
        }
    }

    /// Recusa uma sessão que não é mais deste cofre destrancado.
    ///
    /// É o ponto único que impede a mistura entre cofres: trocar de cofre ou
    /// trancar troca (ou apaga) a sessão do runtime, e qualquer escrita de uma
    /// rodada antiga passa a ser rejeitada antes de tocar o disco.
    pub(crate) fn authorize(&self, session: &SyncSession) -> Result<()> {
        if session.cancel.is_cancelled() {
            return Err(anyhow!("Rodada de sincronia cancelada"));
        }
        let current = self
            .runtime
            .session
            .as_ref()
            .ok_or_else(|| anyhow!("Cofre trancado durante a sincronia"))?;
        if current.id != session.id || self.vault_id() != session.vault_id {
            return Err(anyhow!("Cofre trocado durante a sincronia"));
        }
        Ok(())
    }

    /// Cabeçalho publicado no Drive.
    ///
    /// Carrega os parâmetros do KDF e a chave mestra embrulhada: sem eles um
    /// aparelho novo não chega à mesma chave. O embrulho é o mesmo que está no
    /// cabeçalho local, então o Drive não ganha nada que o disco já não desse.
    pub fn remote_header(&self) -> Result<RemoteHeader> {
        let local = self.read_openptl_file()?;
        Ok(RemoteHeader {
            // O cabeçalho não mudou: subir a versão aqui barraria quem ainda o lê.
            schema_version: crate::constants::MUTATION_LOGIN_SCHEMA_VERSION,
            kdf: local.kdf,
            wrapped_key: local.wrapped_key,
            created_at: local.created_at,
        })
    }

    /// Confere a senha mestre contra o cabeçalho remoto, antes de baixar
    /// qualquer coisa. Desembrulhar a chave mestra É a verificação.
    pub fn password_matches_header(
        vault_id: &str,
        header: &RemoteHeader,
        password: &str,
    ) -> Result<bool> {
        let wrapping = derive_wrapping_key(password.trim(), &header.kdf)?;
        Ok(unwrap_master_key(&wrapping, &header.wrapped_key, vault_id, &header.kdf).is_ok())
    }
}

/// Posse comprovada de um cofre destrancado, exigida por toda operação de
/// sincronia.
///
/// Antes a rodada levava só uma cópia dos dados (`SyncContext`) e reencontrava
/// o cofre pelo mutex várias vezes. Trocar de cofre no meio da rodada fazia os
/// lotes de A serem materializados em B, e a fila de B subir para a pasta de A
/// cifrada com a chave de A. O `id` aqui é conferido contra o do cofre a cada
/// chamada: sessão vencida aborta sem escrever nada.
///
/// Sem `Clone` nem `Debug` de propósito: a chave mestra está dentro.
pub struct SyncSession {
    id: uuid::Uuid,
    /// Cofre a que esta sessão pertence. É o nome do diretório local e o da
    /// pasta remota, o que mantém os dois lados alinhados sem outro registro.
    pub vault_id: String,
    pub key: Zeroizing<[u8; 32]>,
    pub header: RemoteHeader,
    /// Cancelado quando o cofre tranca ou é trocado.
    pub cancel: CancelToken,
}

/// A parte do estado de sincronia que a rodada lê para montar o pedido.
#[derive(Debug, Clone, Default)]
pub struct SyncCursor {
    pub seen: std::collections::BTreeSet<String>,
    pub base_snapshot: Option<uuid::Uuid>,
}
