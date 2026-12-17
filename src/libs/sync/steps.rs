//! Passos de uma rodada, escritos contra o `RemoteStore`.
//!
//! Nada aqui sabe se o destino é o Drive, o GitHub ou a memória de um teste:
//! o `SyncManager` resolve o armazenamento e chama estes passos.

use super::*;

/// O que uma leitura do destino remoto trouxe.
#[derive(Debug, Default)]
pub struct RemoteFetch {
    /// Todos os snapshots ainda não vistos, na ordem da listagem.
    pub snapshots: Vec<(String, RemoteSnapshot)>,
    pub batches: Vec<(String, MutationBatch)>,
    /// Quantos lotes existem lá, para decidir se é hora de compactar.
    pub remote_batch_count: usize,
    /// Arquivos que nao abriram com a chave atual. Ficam registrados como
    /// vistos para nao voltarem a ser baixados a cada rodada.
    pub unreadable: Vec<String>,
}

/// Pasta que tem de existir para o passo seguir.
async fn required_folder(store: &dyn RemoteStore, vault_id: &str) -> Result<String> {
    store
        .ensure_vault_folder(vault_id, true)
        .await?
        .ok_or_else(|| anyhow!("Falha ao preparar a pasta remota do cofre"))
}

async fn read_layout(store: &dyn RemoteStore, folder: &str) -> Result<RemoteLayout> {
    Ok(RemoteLayout::classify(store.list(folder).await?))
}

/// Baixa o que ainda não foi visto e devolve para o cofre aplicar.
///
/// Só os arquivos cujo id remoto é desconhecido são baixados. O id é
/// estável, então o nome pode ser opaco e ainda assim ninguém transfere o
/// mesmo lote duas vezes.
pub(crate) async fn fetch_remote(
    store: &dyn RemoteStore,
    reporter: &Reporter,
    key: &[u8; 32],
    vault_id: &str,
    cancel: &CancelToken,
    seen: &BTreeSet<String>,
) -> Result<RemoteFetch> {
    let Some(folder) = store.ensure_vault_folder(vault_id, false).await? else {
        return Ok(RemoteFetch::default());
    };

    let layout = read_layout(store, &folder).await?;
    let mut fetch = RemoteFetch {
        remote_batch_count: layout.batches.len(),
        ..RemoteFetch::default()
    };

    // TODOS os snapshots ainda não vistos, não só o mais recente.
    //
    // Dois aparelhos cruzam o limite de compactação juntos — o limite é
    // global —, então A publica S1 cobrindo um lote `x` e apaga `x.bin`,
    // enquanto B publica S2 sem `x`. Lendo só o mais recente, S1 nunca era
    // lido por ninguém e a compactação seguinte o apagava como obsoleto:
    // `x` passava a existir só em A. Como `adopt` agora funde, ler todos é
    // barato e independe de ordem.
    for meta in &layout.snapshots {
        if cancel.is_cancelled() {
            return Err(anyhow!("sync_cancelled"));
        }
        if seen.contains(&meta.id) {
            continue;
        }

        let bytes = store.download(meta).await?;
        let snapshot: RemoteSnapshot = match decrypt_remote_blob(
            &bytes,
            key,
            &remote_aad(vault_id, RemoteObjectKind::Snapshot),
        ) {
            Ok(value) => value,
            Err(_) => {
                fetch.unreadable.push(meta.id.clone());
                continue;
            }
        };

        // O nome do arquivo é escolhido por quem escreve na pasta; o
        // `snapshot_id` vem de dentro do payload, autenticado pelo AEAD.
        // Exigir que batam é o que impede republicar um snapshot antigo
        // sob um nome maior para que ele pareça o mais recente.
        match snapshot_id_from_name(meta.file_name()) {
            Some(named) if named == snapshot.snapshot_id => {
                fetch.snapshots.push((meta.id.clone(), snapshot));
            }
            _ => fetch.unreadable.push(meta.id.clone()),
        }
    }

    let missing: Vec<_> = layout
        .batches
        .iter()
        .filter(|file| !seen.contains(&file.id))
        .collect();

    let total = missing.len();
    report_progress(reporter, "downloading", None, 0, total);
    for (index, file) in missing.iter().enumerate() {
        if cancel.is_cancelled() {
            return Err(anyhow!("sync_cancelled"));
        }
        let bytes = store.download(file).await?;
        let aad = remote_aad(vault_id, RemoteObjectKind::Batch);

        // Em duas etapas. Decifrar e ler só a versão separa "não é meu ou
        // está corrompido" de "é de uma versão que eu ainda não entendo".
        // Antes as duas falhas eram iguais, e um lote de versão futura ia
        // para "visto para sempre": depois de atualizar o aplicativo, o
        // aparelho nunca mais o relia.
        match decrypt_remote_blob::<SchemaProbe>(&bytes, key, &aad) {
            Ok(probe) if probe.schema_version > MUTATION_SCHEMA_VERSION => {
                return Err(anyhow!("sync_requires_update"));
            }
            Ok(_) => match decrypt_remote_blob::<MutationBatch>(&bytes, key, &aad) {
                Ok(batch) => fetch.batches.push((file.id.clone(), batch)),
                // Mesma versão e ainda assim não decodifica: o arquivo está
                // corrompido. Vai para quarentena, não para sempre.
                Err(_) => fetch.unreadable.push(file.id.clone()),
            },
            // Não abriu nem para ler a versão: outra chave mestra, ou
            // corrompido, ou um upload flagrado no meio.
            Err(_) => fetch.unreadable.push(file.id.clone()),
        }
        report_progress(reporter, "downloading", None, index + 1, total);
    }

    report_progress(reporter, "complete", None, total, total);
    Ok(fetch)
}

/// Prepara o destino do envio: resolve a pasta e garante o cabeçalho.
///
/// Separado do envio em si para que a fachada possa confirmar cada lote
/// logo depois de subi-lo. A versão anterior usava `?` dentro do laço: se
/// o quinto upload falhasse, os quatro anteriores não eram confirmados e
/// subiam duplicados na rodada seguinte.
pub(crate) async fn prepare_push(
    store: &dyn RemoteStore,
    vault_id: &str,
    header: &RemoteHeader,
) -> Result<String> {
    let folder = required_folder(store, vault_id).await?;
    let layout = read_layout(store, &folder).await?;
    ensure_remote_header(store, &folder, &layout, header).await?;
    Ok(folder)
}

/// Envia um lote e devolve o id do arquivo criado — é o que o cofre grava
/// para não baixar de volta o que ele mesmo acabou de publicar.
pub(crate) async fn push_batch(
    store: &dyn RemoteStore,
    folder: &str,
    key: &[u8; 32],
    vault_id: &str,
    cancel: &CancelToken,
    batch: &MutationBatch,
) -> Result<String> {
    if cancel.is_cancelled() {
        return Err(anyhow!("sync_cancelled"));
    }
    let bytes = encrypt_remote_blob(batch, key, &remote_aad(vault_id, RemoteObjectKind::Batch))?;
    let created = store.create(folder, &batch.file_name(), bytes).await?;
    Ok(created.id)
}

/// Publica um snapshot e apaga os lotes que ele resume.
///
/// Podar é seguro porque o snapshot é estado completo: um aparelho que
/// ficou para trás adota o snapshot e reenvia o que ainda tinha na fila,
/// que o relógio lógico reconcilia.
pub(crate) async fn compact(
    store: &dyn RemoteStore,
    reporter: &Reporter,
    key: &[u8; 32],
    vault_id: &str,
    cancel: &CancelToken,
    snapshot: &RemoteSnapshot,
    absorbed: &BTreeSet<String>,
) -> Result<String> {
    let folder = required_folder(store, vault_id).await?;

    // A compactacao tambem confere: antes ela era o unico passo que ignorava
    // o cancelamento e seguia publicando snapshot depois do pedido de parar.
    if cancel.is_cancelled() {
        return Err(anyhow!("sync_cancelled"));
    }

    let layout = read_layout(store, &folder).await?;

    let bytes = encrypt_remote_blob(
        snapshot,
        key,
        &remote_aad(vault_id, RemoteObjectKind::Snapshot),
    )?;
    let created = store.create(&folder, &snapshot.file_name(), bytes).await?;

    // Só o que ESTE aparelho comprovadamente absorveu.
    //
    // Antes a escolha era por nome de arquivo — que quem escreve na pasta
    // controla — e os snapshots obsoletos eram "todos menos o último da
    // minha listagem", inclusive os que este aparelho nunca fundiu. Dois
    // aparelhos compactando ao mesmo tempo faziam um apagar o snapshot do
    // outro antes que alguém o lesse, e o lote que só aquele snapshot
    // cobria sumia.
    //
    // `absorbed` são ids de arquivo remoto que o diário registrou como
    // aplicados: não dependem de nome e não podem ser forjados de fora.
    let removable: Vec<_> = layout
        .batches
        .iter()
        .chain(layout.snapshots.iter())
        .filter(|file| file.id != created.id && absorbed.contains(&file.id))
        .collect();

    let total = removable.len();
    report_progress(reporter, "compacting", None, 0, total);
    for (index, file) in removable.iter().enumerate() {
        store.delete(&folder, file).await?;
        report_progress(reporter, "compacting", None, index + 1, total);
    }
    report_progress(reporter, "complete", None, total, total);

    Ok(created.id)
}

/// Diz se há cofre no destino e devolve o cabeçalho, que carrega o salt
/// necessário para validar a senha mestre num aparelho novo.
pub(crate) async fn probe(store: &dyn RemoteStore, vault_id: &str) -> Result<Option<RemoteHeader>> {
    let Some(folder) = store.ensure_vault_folder(vault_id, false).await? else {
        return Ok(None);
    };

    let layout = read_layout(store, &folder).await?;
    // Do mais novo para o mais antigo: a senha corrente abre o mais novo.
    let Some(file) = layout.headers.last() else {
        return Ok(None);
    };

    read_remote_header(store, file).await.map(Some)
}

/// Apaga tudo o que o cofre tem no destino, e a pasta por último.
pub(crate) async fn delete_backup(store: &dyn RemoteStore, vault_id: &str) -> Result<()> {
    let Some(folder) = store.ensure_vault_folder(vault_id, false).await? else {
        return Ok(());
    };

    for file in store.list(&folder).await? {
        store.delete(&folder, &file).await?;
    }

    store.delete_folder(&folder).await
}
