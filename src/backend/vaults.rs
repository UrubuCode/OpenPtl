//! Gestão dos cofres e do ciclo de vida do que está aberto.
//!
//! O usuário pode manter vários cofres — pessoal, trabalho, cliente — e cada
//! um é um diretório fechado em si, com senha mestre, log de mutações e pasta
//! remota próprios. Trocar de cofre tranca o anterior antes de abrir o
//! seguinte: deixar a chave de um em memória enquanto outro está em uso
//! misturaria contextos que existem justamente para ficar separados.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::MutexGuard;

use anyhow::{anyhow, Result};

use super::Backend;
use crate::constants::DEFAULT_VAULT_LABEL;
use crate::libs::models::{SyncTarget, VaultEntry, VaultStatus};
use crate::libs::vault::{VaultManager, VaultRegistry, MIN_MASTER_PASSWORD};

impl Backend {
    /// Cofres cadastrados, na ordem em que foram criados.
    pub fn vaults(&self) -> Result<Vec<VaultEntry>> {
        Ok(self.registry()?.list())
    }

    pub fn selected_vault(&self) -> Result<Option<VaultEntry>> {
        Ok(self.registry()?.selected())
    }

    /// Cria um cofre e passa a apontar para ele. O cofre nasce sem senha
    /// mestre: quem define é a tela de abertura, como num aparelho novo.
    pub fn vault_create(&self, label: &str) -> Result<VaultStatus> {
        let path = {
            let mut registry = self.registry()?;
            registry.create(label)?;
            registry.selected_path()?
        };
        self.reopen_vault(path)
    }

    /// Cofres que existem no Drive deste usuario e ainda nao estao aqui.
    ///
    /// Sem isto nao havia como um segundo aparelho apontar para a mesma pasta:
    /// `vault_create` sorteia um id novo, e a sincronizacao virava backup de um
    /// aparelho so.
    pub fn remote_vaults(&self) -> Result<Vec<String>> {
        self.remote_vaults_at(SyncTarget::default())
    }

    /// O mesmo, olhando o destino dado: e como um aparelho novo acha um cofre
    /// que mora no GitHub, antes de existir cofre local para guardar a escolha.
    pub fn remote_vaults_at(&self, target: SyncTarget) -> Result<Vec<String>> {
        let known: std::collections::BTreeSet<String> = self
            .registry()?
            .list()
            .into_iter()
            .map(|entry| entry.id)
            .collect();

        let sync = Arc::clone(&self.sync);
        let found = self.runtime.block_on(async move {
            let mut manager = sync.lock().await;
            manager.use_target(target);
            manager.remote_vaults().await
        })?;

        Ok(found.into_iter().filter(|id| !known.contains(id)).collect())
    }

    /// Entra num cofre que ja existe no Drive, adotando o id DELE.
    ///
    /// O conteudo nao vem junto: chega depois, pelo log. Aqui so nasce o cofre
    /// local alinhado com o remoto.
    pub fn vault_join_remote(&self, id: &str, label: &str, password: &str) -> Result<VaultStatus> {
        self.vault_join_remote_at(SyncTarget::default(), id, label, password)
    }

    /// Entra num cofre que mora no destino dado, e grava nele essa escolha.
    pub fn vault_join_remote_at(
        &self,
        target: SyncTarget,
        id: &str,
        label: &str,
        password: &str,
    ) -> Result<VaultStatus> {
        let header = {
            let vault_id = id.to_string();
            let sync = Arc::clone(&self.sync);
            let target = target.clone();
            self.runtime
                .block_on(async move {
                    let mut manager = sync.lock().await;
                    manager.use_target(target);
                    manager.probe_remote(&vault_id).await
                })?
                .ok_or_else(|| anyhow!("Nao ha cofre com esse id no destino remoto"))?
        };

        // A senha e conferida ANTES de criar qualquer coisa no disco: senha
        // errada nao pode deixar um cofre meio criado no indice.
        if !VaultManager::password_matches_header(id, &header, password)? {
            return Err(anyhow!("Senha mestre invalida para este cofre"));
        }

        let path = {
            let mut registry = self.registry()?;
            registry.adopt_remote(id, label)?;
            registry.path_of(id)?
        };

        self.reopen_vault(path)?;
        let mut vault = self.vault()?;
        let status = vault.init_from_remote_header(password, &header)?;
        // O cofre nasce apontando para onde foi achado. O conteudo vem de la,
        // entao nao ha o que semear.
        if target != SyncTarget::default() {
            vault.set_sync_target(target)?;
            vault.mark_sync_seeded()?;
        }
        Ok(status)
    }

    /// Troca o cofre em uso. O anterior é trancado antes: manter a chave de um
    /// cofre em memória enquanto outro está aberto é vazamento entre contextos
    /// que deveriam ser estanques.
    pub fn vault_select(&self, id: &str) -> Result<VaultStatus> {
        let path = {
            let mut registry = self.registry()?;
            registry.select(id)?;
            registry.path_of(id)?
        };
        self.reopen_vault(path)
    }

    pub fn vault_rename(&self, id: &str, label: &str) -> Result<Vec<VaultEntry>> {
        let mut registry = self.registry()?;
        registry.rename(id, label)?;
        Ok(registry.list())
    }

    /// Apaga um cofre e tudo o que ele guarda neste aparelho.
    ///
    /// O conteúdo no Drive continua intacto: apagá-lo daqui destruiria o cofre
    /// para os outros aparelhos, e isso não pode ser efeito colateral de uma
    /// limpeza local.
    pub fn vault_delete(&self, id: &str) -> Result<VaultStatus> {
        let path = {
            let mut registry = self.registry()?;
            registry.remove(id)?;
            // Sobra de aparência não impede apagar o cofre.
            let _ = crate::libs::vault_looks::remove(registry.storage_root(), id);
            if registry.list().is_empty() {
                registry.create(DEFAULT_VAULT_LABEL)?;
            }
            registry.selected_path()?
        };
        self.reopen_vault(path)
    }

    fn reopen_vault(&self, path: PathBuf) -> Result<VaultStatus> {
        let mut guard = self
            .vault
            .lock()
            .map_err(|_| anyhow!("Cofre indisponivel"))?;
        guard.lock();
        *guard = VaultManager::open_at(path)?;
        guard.status()
    }

    pub(super) fn registry(&self) -> Result<MutexGuard<'_, VaultRegistry>> {
        self.registry
            .lock()
            .map_err(|_| anyhow!("Indice de cofres indisponivel"))
    }

    /// Anota no índice que o cofre selecionado passou a ter senha mestre.
    fn sync_registry_flag(&self, status: &VaultStatus) {
        let Ok(mut registry) = self.registry() else {
            return;
        };
        let Some(id) = registry.selected_id() else {
            return;
        };
        let _ = registry.mark_initialized(&id, status.initialized);
    }

    pub fn status(&self) -> Result<VaultStatus> {
        self.vault()?.status()
    }

    pub fn initialize(&self, password: &str) -> Result<VaultStatus> {
        let status = self.vault()?.init(password.to_owned())?;
        self.sync_registry_flag(&status);
        Ok(status)
    }

    pub fn unlock(&self, password: &str) -> Result<VaultStatus> {
        let status = self.vault()?.unlock(password.to_owned())?;
        self.browser.reset_failures();
        self.sync_registry_flag(&status);
        Ok(status)
    }

    pub fn lock(&self) -> Result<VaultStatus> {
        // The burst count belongs to an open session. Carrying it across a
        // lock would make the first delivery after unlocking look like the
        // ninth, and ask for a confirmation nobody could explain.
        self.browser.forget_burst();
        Ok(self.vault()?.lock())
    }

    /// Troca a senha mestre. A confirmação é conferida antes de tocar no cofre:
    /// uma divergência aqui evita recriptografar tudo com uma senha digitada
    /// errada, que trancaria o usuário para fora dos próprios dados.
    pub fn change_master_password(
        &self,
        current: &str,
        next: &str,
        confirmation: &str,
    ) -> Result<()> {
        if next != confirmation {
            return Err(anyhow!("A nova senha e a confirmacao nao coincidem"));
        }
        if next.chars().count() < MIN_MASTER_PASSWORD {
            return Err(anyhow!(
                "A nova senha precisa de ao menos {} caracteres",
                MIN_MASTER_PASSWORD
            ));
        }

        let mut vault = self.vault()?;
        vault.verify_master_password(current)?;
        vault.change_master_password(current.to_owned(), next.to_owned())?;
        Ok(())
    }
}
