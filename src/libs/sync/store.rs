//! Armazenamento remoto do cofre, sem saber quem está do outro lado.
//!
//! A sincronização precisa de pouco: achar a pasta do cofre, listar, criar,
//! baixar e apagar. Tudo o que ela sabe sobre nomes e layout vive em
//! `remote.rs`; aqui só passa o transporte. É o que deixa o Drive, o GitHub e
//! um armazenamento em memória, nos testes, servirem a mesma rodada.

use anyhow::Result;
use async_trait::async_trait;

/// Um arquivo da pasta remota do cofre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteFile {
    /// Identificador estável dado pelo armazenamento. É o que o diário local
    /// grava como "já visto": o nome é escolhido por quem escreve na pasta, o
    /// id não.
    pub(crate) id: String,
    pub(crate) name: String,
}

impl RemoteFile {
    pub(crate) fn file_name(&self) -> &str {
        &self.name
    }
}

/// O que a sincronização exige de um destino.
///
/// Não há operação de atualizar: objetos remotos são imutáveis, e criar é a
/// única escrita. Um destino que só soubesse reescrever não serviria.
#[async_trait]
pub(crate) trait RemoteStore: Send + Sync {
    /// Resolve a pasta do cofre e devolve a referência que as demais chamadas
    /// recebem. `None` quando ela não existe e não era para criar.
    async fn ensure_vault_folder(
        &self,
        vault_id: &str,
        create_if_missing: bool,
    ) -> Result<Option<String>>;

    /// Todos os arquivos `.bin` da pasta, sem perder páginas.
    async fn list(&self, folder: &str) -> Result<Vec<RemoteFile>>;

    /// Cria o arquivo já com o conteúdo: ele nunca pode existir vazio.
    async fn create(&self, folder: &str, name: &str, content: Vec<u8>) -> Result<RemoteFile>;

    async fn download(&self, file: &RemoteFile) -> Result<Vec<u8>>;

    async fn delete(&self, folder: &str, file: &RemoteFile) -> Result<()>;

    /// Remove a pasta do cofre depois de esvaziada.
    async fn delete_folder(&self, folder: &str) -> Result<()>;

    /// Ids dos cofres que existem neste destino.
    async fn list_vaults(&self) -> Result<Vec<String>>;
}
