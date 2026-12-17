//! Armazenamento remoto em memória, só para testes.
//!
//! Comporta-se como um destino honesto: ids estáveis e únicos, pasta que só
//! existe depois de criada e nomes repetidos convivendo, como no Drive. Conta
//! os downloads para que um teste possa provar que nada foi baixado duas vezes.

use std::collections::BTreeMap;
use std::sync::Mutex;

use anyhow::{anyhow, Result};
use async_trait::async_trait;

use super::store::{RemoteFile, RemoteStore};

#[derive(Default)]
struct Inner {
    folders: BTreeMap<String, Vec<(RemoteFile, Vec<u8>)>>,
    next_id: u64,
    downloads: usize,
}

#[derive(Default)]
pub(crate) struct MemoryStore {
    inner: Mutex<Inner>,
}

impl MemoryStore {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn with<T>(&self, apply: impl FnOnce(&mut Inner) -> T) -> T {
        apply(&mut self.inner.lock().expect("armazenamento de teste"))
    }

    pub(crate) fn downloads(&self) -> usize {
        self.with(|inner| inner.downloads)
    }

    /// Nomes dos arquivos de um cofre, em ordem.
    pub(crate) fn names(&self, vault_id: &str) -> Vec<String> {
        self.with(|inner| {
            let mut names: Vec<String> = inner
                .folders
                .get(vault_id)
                .map(|files| files.iter().map(|(file, _)| file.name.clone()).collect())
                .unwrap_or_default();
            names.sort();
            names
        })
    }

    /// Troca o nome de um arquivo sem tocar no conteúdo, como faria alguém
    /// com acesso de escrita à pasta.
    pub(crate) fn rename(&self, vault_id: &str, from: &str, to: &str) {
        self.with(|inner| {
            for (file, _) in inner.folders.get_mut(vault_id).into_iter().flatten() {
                if file.name == from {
                    file.name = to.to_string();
                }
            }
        });
    }
}

#[async_trait]
impl RemoteStore for MemoryStore {
    async fn ensure_vault_folder(
        &self,
        vault_id: &str,
        create_if_missing: bool,
    ) -> Result<Option<String>> {
        Ok(self.with(|inner| {
            if create_if_missing {
                inner.folders.entry(vault_id.to_string()).or_default();
            }
            inner
                .folders
                .contains_key(vault_id)
                .then(|| vault_id.to_string())
        }))
    }

    async fn list(&self, folder: &str) -> Result<Vec<RemoteFile>> {
        self.with(|inner| {
            inner
                .folders
                .get(folder)
                .map(|files| files.iter().map(|(file, _)| file.clone()).collect())
                .ok_or_else(|| anyhow!("pasta inexistente"))
        })
    }

    async fn create(&self, folder: &str, name: &str, content: Vec<u8>) -> Result<RemoteFile> {
        self.with(|inner| {
            inner.next_id += 1;
            let file = RemoteFile {
                id: format!("mem-{}", inner.next_id),
                name: name.to_string(),
            };
            inner
                .folders
                .get_mut(folder)
                .ok_or_else(|| anyhow!("pasta inexistente"))?
                .push((file.clone(), content));
            Ok(file)
        })
    }

    async fn download(&self, file: &RemoteFile) -> Result<Vec<u8>> {
        self.with(|inner| {
            inner.downloads += 1;
            inner
                .folders
                .values()
                .flatten()
                .find(|(stored, _)| stored.id == file.id)
                .map(|(_, content)| content.clone())
                .ok_or_else(|| anyhow!("arquivo inexistente"))
        })
    }

    async fn delete(&self, folder: &str, file: &RemoteFile) -> Result<()> {
        self.with(|inner| {
            let files = inner
                .folders
                .get_mut(folder)
                .ok_or_else(|| anyhow!("pasta inexistente"))?;
            files.retain(|(stored, _)| stored.id != file.id);
            Ok(())
        })
    }

    async fn delete_folder(&self, folder: &str) -> Result<()> {
        self.with(|inner| {
            inner.folders.remove(folder);
        });
        Ok(())
    }

    async fn list_vaults(&self) -> Result<Vec<String>> {
        Ok(self.with(|inner| inner.folders.keys().cloned().collect()))
    }
}
