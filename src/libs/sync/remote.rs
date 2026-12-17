use anyhow::{Context, Result};
use uuid::Uuid;

use super::store::{RemoteFile, RemoteStore};
use crate::constants::{REMOTE_HEADER_PREFIX, REMOTE_SNAPSHOT_PREFIX};
use crate::libs::mutations::RemoteHeader;

/// Layout da pasta remota.
///
/// - `header.bin` — salt e verificador da chave mestre, gravado uma vez.
/// - `snapshot-<uuidv7>.bin` — estado completo, publicado na compactação.
/// - `<uuidv7>.bin` — um lote de mutações, imutável.
///
/// Os lotes têm nome opaco de propósito: prefixá-los com o dispositivo
/// entregaria ao Google quantos aparelhos existem e qual muda mais. O prefixo
/// dos snapshots é a única concessão — sem ele, achar o snapshot obrigaria a
/// baixar a pasta inteira a cada sincronia.
/// Nomes que só o esquema anterior — um arquivo fixo por área — produzia.
///
/// O log de mutações nunca gera nenhum deles: um lote é um UUID, o snapshot
/// tem prefixo próprio e o cabeçalho é `header.bin`. Encontrar um destes é
/// prova de que sobrou de antes, e por isso pode ser apagado sem ambiguidade —
/// diferente de um arquivo que apenas não descriptografa, que pode pertencer a
/// outra chave mestre.

#[derive(Debug, Default)]
pub(crate) struct RemoteLayout {
    /// Cabecalhos publicados, do mais antigo ao mais novo pelo nome.
    pub(crate) headers: Vec<RemoteFile>,
    pub(crate) snapshots: Vec<RemoteFile>,
    pub(crate) batches: Vec<RemoteFile>,
}

impl RemoteLayout {
    pub(crate) fn classify(files: Vec<RemoteFile>) -> Self {
        let mut layout = Self::default();

        for file in files {
            let name = file.file_name().to_string();
            if name.starts_with(REMOTE_HEADER_PREFIX) {
                layout.headers.push(file);
            } else if name.starts_with(REMOTE_SNAPSHOT_PREFIX) {
                layout.snapshots.push(file);
            } else {
                layout.batches.push(file);
            }
        }

        // UUIDv7 no nome dá ordenação aproximada por criação, o que só serve
        // para escolher o snapshot mais recente e para depurar. A ordem que
        // vale na aplicação é a do relógio lógico, dentro do payload.
        layout
            .snapshots
            .sort_by(|a, b| a.file_name().cmp(b.file_name()));
        layout
            .batches
            .sort_by(|a, b| a.file_name().cmp(b.file_name()));
        layout
    }
}

/// Garante que a pasta remota tenha o cabeçalho. Sem ele um aparelho novo não
/// consegue derivar a mesma chave e não abriria nenhum lote.
pub(crate) async fn ensure_remote_header(
    store: &dyn RemoteStore,
    folder: &str,
    layout: &RemoteLayout,
    header: &RemoteHeader,
) -> Result<()> {
    // Publica quando nao ha cabecalho OU quando o mais recente ja nao
    // corresponde ao local. E assim que uma troca de senha chega aos outros
    // aparelhos: sem isso o cabecalho remoto ficava com o embrulho antigo,
    // e um aparelho novo precisava da senha anterior para sempre.
    if let Some(newest) = layout.headers.last() {
        if let Ok(remote) = read_remote_header(store, newest).await {
            if remote.wrapped_key.ciphertext == header.wrapped_key.ciphertext
                && remote.kdf == header.kdf
            {
                return Ok(());
            }
        }
    }

    let bytes = serde_json::to_vec(header).context("Falha ao serializar cabeçalho remoto")?;
    store
        .create(
            folder,
            &format!("{}{}.bin", REMOTE_HEADER_PREFIX, Uuid::now_v7()),
            bytes,
        )
        .await?;
    Ok(())
}

pub(crate) async fn read_remote_header(
    store: &dyn RemoteStore,
    file: &RemoteFile,
) -> Result<RemoteHeader> {
    let bytes = store.download(file).await?;
    serde_json::from_slice(&bytes).context("Cabeçalho remoto inválido")
}

pub(crate) fn batch_id_from_name(name: &str) -> Option<Uuid> {
    Uuid::parse_str(name.strip_suffix(".bin")?).ok()
}

pub(crate) fn snapshot_id_from_name(name: &str) -> Option<Uuid> {
    let trimmed = name
        .strip_prefix(REMOTE_SNAPSHOT_PREFIX)?
        .strip_suffix(".bin")?;
    Uuid::parse_str(trimmed).ok()
}
