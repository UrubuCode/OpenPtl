use super::*;

impl SyncManager {
    pub fn new() -> Self {
        Self
    }

    pub async fn delete_remote_backup(
        &mut self,
        server_address: &str,
        fallback_addresses: &[String],
        vault_id: &str,
    ) -> Result<()> {
        let access_token =
            access_token_from_refresh_with_fallback(server_address, fallback_addresses).await?;
        let client = Client::new();

        let Some(folder_id) = ensure_vault_folder(&client, &access_token, vault_id, false).await?
        else {
            return Ok(());
        };

        for file in list_drive_files(&client, &access_token, &folder_id).await? {
            delete_drive_file(&client, &access_token, &file.id).await?;
        }

        delete_drive_file(&client, &access_token, &folder_id).await?;
        Ok(())
    }

    pub async fn google_login(
        &mut self,
        cancel: &CancelToken,
        reporter: &Reporter,
        server_address: &str,
        client_id: Option<String>,
    ) -> Result<SyncState> {
        set_pending_client_id(client_id.clone());
        let pending = SyncState {
            connected: false,
            status: "running".to_string(),
            message: BackendMessage::key("sync_login_opening_browser"),
            last_sync_at: None,
            pending_user_code: None,
            verification_url: None,
        };
        reporter.status(pending.clone());

        // Callback por porta local em todas as plataformas. O frontend Tauri
        // usava deep link no Windows, que dependia de um plugin que não existe
        // mais aqui; o loopback é também o recomendado para apps desktop.
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("Falha ao abrir porta local para callback")?;
        let local_port = listener.local_addr()?.port();
        let callback_url = format!("http://localhost:{}/callback", local_port);
        let login_url = match &client_id {
            Some(id) => format!(
                "{}/auth/google?local_callback={}&client_id={}",
                server_address,
                urlencoding::encode(&callback_url),
                urlencoding::encode(id)
            ),
            None => format!(
                "{}/auth/google?local_callback={}",
                server_address,
                urlencoding::encode(&callback_url)
            ),
        };

        open_login_url(&login_url)?;
        let result = tokio::select! {
            result = tokio::time::timeout(AUTH_CALLBACK_TIMEOUT, wait_for_callback(&listener)) => {
                finalize_auth_result(reporter, result)?
            }
            _ = cancel.cancelled() => {
                let state = cancelled_state();
                reporter.status(state.clone());
                state
            }
        };
        Ok(result)
    }

    /// Baixa o que ainda não foi visto e devolve para o cofre aplicar.
    ///
    /// Só os arquivos cujo id do Drive é desconhecido são baixados. O id é
    /// estável, então o nome pode ser opaco e ainda assim ninguém transfere o
    /// mesmo lote duas vezes.
    pub async fn fetch_remote(
        &mut self,
        reporter: &Reporter,
        key: &[u8; 32],
        vault_id: &str,
        cancel: &CancelToken,
        seen: &BTreeSet<String>,
    ) -> Result<RemoteFetch> {
        let client = Client::new();
        let access_token = self.access_token().await?;

        let Some(folder_id) = ensure_vault_folder(&client, &access_token, vault_id, false).await?
        else {
            return Ok(RemoteFetch::default());
        };

        let layout =
            RemoteLayout::classify(list_drive_files(&client, &access_token, &folder_id).await?);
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

            let bytes = download_file_bytes(&client, &access_token, &meta.id).await?;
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
            let bytes = download_file_bytes(&client, &access_token, &file.id).await?;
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

    /// Envia os lotes enfileirados, um arquivo imutável por lote.
    ///
    /// Devolve, para cada lote, o id do arquivo criado — é o que o cofre grava
    /// para não baixar de volta o que ele mesmo acabou de publicar.
    /// Prepara o destino do envio: resolve a pasta e garante o cabeçalho.
    ///
    /// Separado do envio em si para que a fachada possa confirmar cada lote
    /// logo depois de subi-lo. A versão anterior usava `?` dentro do laço: se
    /// o quinto upload falhasse, os quatro anteriores não eram confirmados e
    /// subiam duplicados na rodada seguinte.
    pub async fn begin_push(
        &mut self,
        vault_id: &str,
        header: &RemoteHeader,
    ) -> Result<PushTarget> {
        let client = Client::new();
        let access_token = self.access_token().await?;

        let folder_id = ensure_vault_folder(&client, &access_token, vault_id, true)
            .await?
            .ok_or_else(|| anyhow!("Falha ao preparar pasta OpenPtl no Google Drive"))?;

        let layout =
            RemoteLayout::classify(list_drive_files(&client, &access_token, &folder_id).await?);
        ensure_remote_header(&client, &access_token, &folder_id, &layout, header).await?;

        Ok(PushTarget {
            client,
            access_token,
            folder_id,
        })
    }

    /// Envia um lote e devolve o id do arquivo criado.
    pub async fn push_one(
        &mut self,
        target: &PushTarget,
        key: &[u8; 32],
        vault_id: &str,
        cancel: &CancelToken,
        batch: &MutationBatch,
    ) -> Result<String> {
        if cancel.is_cancelled() {
            return Err(anyhow!("sync_cancelled"));
        }
        let bytes =
            encrypt_remote_blob(batch, key, &remote_aad(vault_id, RemoteObjectKind::Batch))?;
        let created = create_drive_object(
            &target.client,
            &target.access_token,
            &target.folder_id,
            &batch.file_name(),
            bytes,
        )
        .await?;
        Ok(created.id)
    }

    /// Publica um snapshot e apaga os lotes que ele resume.
    ///
    /// Podar é seguro porque o snapshot é estado completo: um aparelho que
    /// ficou para trás adota o snapshot e reenvia o que ainda tinha na fila,
    /// que o relógio lógico reconcilia.
    pub async fn compact(
        &mut self,
        reporter: &Reporter,
        key: &[u8; 32],
        vault_id: &str,
        cancel: &CancelToken,
        snapshot: &RemoteSnapshot,
        absorbed: &BTreeSet<String>,
    ) -> Result<String> {
        let client = Client::new();
        let access_token = self.access_token().await?;

        let folder_id = ensure_vault_folder(&client, &access_token, vault_id, true)
            .await?
            .ok_or_else(|| anyhow!("Falha ao preparar pasta OpenPtl no Google Drive"))?;

        // A compactacao tambem confere: antes ela era o unico passo que ignorava
        // o cancelamento e seguia publicando snapshot depois do pedido de parar.
        if cancel.is_cancelled() {
            return Err(anyhow!("sync_cancelled"));
        }

        let layout =
            RemoteLayout::classify(list_drive_files(&client, &access_token, &folder_id).await?);

        let bytes = encrypt_remote_blob(
            snapshot,
            key,
            &remote_aad(vault_id, RemoteObjectKind::Snapshot),
        )?;
        let created = create_drive_object(
            &client,
            &access_token,
            &folder_id,
            &snapshot.file_name(),
            bytes,
        )
        .await?;

        // Só o que ESTE aparelho comprovadamente absorveu.
        //
        // Antes a escolha era por nome de arquivo — que quem escreve na pasta
        // controla — e os snapshots obsoletos eram "todos menos o último da
        // minha listagem", inclusive os que este aparelho nunca fundiu. Dois
        // aparelhos compactando ao mesmo tempo faziam um apagar o snapshot do
        // outro antes que alguém o lesse, e o lote que só aquele snapshot
        // cobria sumia.
        //
        // `absorbed` são ids de arquivo do Drive que o diário registrou como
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
            delete_drive_file(&client, &access_token, &file.id).await?;
            report_progress(reporter, "compacting", None, index + 1, total);
        }
        report_progress(reporter, "complete", None, total, total);

        Ok(created.id)
    }

    /// Diz se há cofre no Drive e devolve o cabeçalho, que carrega o salt
    /// necessário para validar a senha mestre num aparelho novo.
    pub async fn probe_remote(&mut self, vault_id: &str) -> Result<Option<RemoteHeader>> {
        let client = Client::new();
        let access_token = self.access_token().await?;

        let Some(folder_id) = ensure_vault_folder(&client, &access_token, vault_id, false).await?
        else {
            return Ok(None);
        };

        let layout =
            RemoteLayout::classify(list_drive_files(&client, &access_token, &folder_id).await?);
        let Some(file) = layout.header.as_ref() else {
            return Ok(None);
        };

        read_remote_header(&client, &access_token, file)
            .await
            .map(Some)
    }

    /// Apaga no Drive o que sobrou dos esquemas anteriores.
    ///
    /// São duas fontes. Os arquivos soltos na raiz `OpenPtl/`, que hoje só
    /// abriga pastas de cofre — qualquer arquivo ali é de antes de os cofres
    /// ganharem diretório. E, dentro da pasta do cofre, os nomes fixos do
    /// esquema que precedeu o log de mutações.
    ///
    /// Nada é apagado por não descriptografar: isso também aconteceria com um
    /// lote de outra chave mestre, e confundir os dois destruiria histórico
    /// válido.
    pub async fn purge_legacy(&mut self, vault_id: &str, reporter: &Reporter) -> Result<usize> {
        let client = Client::new();
        let access_token = self.access_token().await?;

        let Some(root_id) = ensure_named_folder(
            &client,
            &access_token,
            DRIVE_ROOT_FOLDER_NAME,
            DRIVE_TOP_PARENT_ID,
            false,
        )
        .await?
        else {
            return Ok(0);
        };

        let mut stale = list_drive_files(&client, &access_token, &root_id).await?;

        if let Some(folder_id) =
            ensure_vault_folder(&client, &access_token, vault_id, false).await?
        {
            let layout =
                RemoteLayout::classify(list_drive_files(&client, &access_token, &folder_id).await?);
            stale.extend(layout.legacy);
        }

        let total = stale.len();
        if total == 0 {
            return Ok(0);
        }

        report_progress(reporter, "cleaning_remote", None, 0, total);
        for (index, file) in stale.iter().enumerate() {
            delete_drive_file(&client, &access_token, &file.id).await?;
            report_progress(reporter, "cleaning_remote", None, index + 1, total);
        }
        report_progress(reporter, "complete", None, total, total);
        Ok(total)
    }

    /// Endereços do servidor de auth, guardados para as chamadas seguintes.
    pub fn use_servers(&mut self, address: String, fallbacks: Vec<String>) {
        set_auth_endpoints(address, fallbacks);
    }

    /// Cofre sobre o qual as próximas operações agem.
    async fn access_token(&self) -> Result<String> {
        let (address, fallbacks) = auth_endpoints();
        access_token_from_refresh_with_fallback(&address, &fallbacks).await
    }
}

/// O que uma leitura do Drive trouxe.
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

fn batch_id_from_name(name: &str) -> Option<Uuid> {
    Uuid::parse_str(name.strip_suffix(".bin")?).ok()
}

fn snapshot_id_from_name(name: &str) -> Option<Uuid> {
    let trimmed = name
        .strip_prefix(REMOTE_SNAPSHOT_PREFIX)?
        .strip_suffix(".bin")?;
    Uuid::parse_str(trimmed).ok()
}

/// Quem está logado, lido direto do keychain.
///
/// Função livre, fora do `SyncManager`: ela só toca o keychain, e exigir o
/// mutex fazia a interface mostrar "desconectado" a cada 500 ms durante uma
/// rodada, porque o `try_lock` falhava.
pub fn logged_user() -> Option<SyncLoggedUser> {
    let email = load_user_field(KEYRING_USER_EMAIL)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let name = load_user_field(KEYRING_USER_NAME)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let picture_url = load_user_field(KEYRING_USER_PICTURE)
        .ok()
        .filter(|value| !value.trim().is_empty());

    if email.is_none() && name.is_none() && picture_url.is_none() {
        return None;
    }

    Some(SyncLoggedUser {
        name,
        email,
        picture_url,
    })
}

/// Apaga a sessão do Google guardada no keychain.
///
/// Também livre: com `try_lock` o logout virava no-op silencioso durante uma
/// rodada ou um login.
pub fn clear_local_auth() {
    delete_keyring_field(KEYRING_REFRESH_TOKEN);
    delete_keyring_field(KEYRING_USER_EMAIL);
    delete_keyring_field(KEYRING_USER_NAME);
    delete_keyring_field(KEYRING_USER_PICTURE);
}
/// Destino de um envio: pasta ja resolvida e credencial ja obtida.
///
/// Existe para que a rodada resolva a pasta uma vez e confirme cada lote
/// logo apos o upload, em vez de confirmar todos no fim.
pub struct PushTarget {
    client: Client,
    access_token: String,
    folder_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::REMOTE_HEADER_FILE_NAME;

    #[test]
    fn a_batch_file_name_round_trips_through_its_id() {
        let id = Uuid::now_v7();
        assert_eq!(batch_id_from_name(&format!("{id}.bin")), Some(id));
    }

    #[test]
    fn a_snapshot_is_never_mistaken_for_a_batch() {
        let id = Uuid::now_v7();
        let name = format!("{REMOTE_SNAPSHOT_PREFIX}{id}.bin");
        assert_eq!(batch_id_from_name(&name), None);
        assert_eq!(snapshot_id_from_name(&name), Some(id));
    }

    #[test]
    fn the_header_is_neither_a_batch_nor_a_snapshot() {
        assert_eq!(batch_id_from_name(REMOTE_HEADER_FILE_NAME), None);
        assert_eq!(snapshot_id_from_name(REMOTE_HEADER_FILE_NAME), None);
    }
    /// O nome do snapshot tem de bater com o id de dentro do payload.
    #[test]
    fn snapshot_name_must_match_the_id_inside() {
        let id = Uuid::now_v7();
        let name = format!("{}{}.bin", REMOTE_SNAPSHOT_PREFIX, id);
        assert_eq!(snapshot_id_from_name(&name), Some(id));

        let other = Uuid::now_v7();
        let renamed = format!("{}{}.bin", REMOTE_SNAPSHOT_PREFIX, other);
        assert_ne!(
            snapshot_id_from_name(&renamed),
            Some(id),
            "renomear o arquivo nao pode passar pela validacao"
        );

        assert_eq!(snapshot_id_from_name("snapshot-nao-uuid.bin"), None);
        assert_eq!(snapshot_id_from_name(&format!("{}.bin", id)), None);
    }
}
