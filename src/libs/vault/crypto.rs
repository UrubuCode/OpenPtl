use super::*;

/// Android/iOS have no such file, so this is desktop-only.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) fn legacy_known_hosts_content() -> Option<String> {
    let base = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    let path = PathBuf::from(base).join(".ssh").join("known_hosts");
    fs::read_to_string(path)
        .ok()
        .filter(|content| !content.trim().is_empty())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) fn legacy_known_hosts_content() -> Option<String> {
    None
}

pub(crate) fn ensure_default_server(servers: &mut Vec<AuthServer>) {
    if !servers.iter().any(|item| item.id == "default") {
        servers.push(AuthServer::default_server());
    }
}

pub(crate) fn ensure_uuid(value: &str, kind: &str) -> Result<()> {
    if uuid::Uuid::parse_str(value).is_err() {
        return Err(anyhow!("ID de {} invalido: {}", kind, value));
    }
    Ok(())
}

/// Parâmetros do Argon2id, gravados no cabeçalho e autenticados pelo AEAD que
/// embrulha a chave mestra.
///
/// Ficam no arquivo, e não fixos no código, para que endurecer o KDF depois
/// não exija quebrar o formato: um cofre antigo abre com os parâmetros dele e
/// é reembrulhado com os novos na próxima troca de senha.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    /// Memória em KiB.
    pub m_cost: u32,
    /// Número de passes.
    pub t_cost: u32,
    /// Lanes.
    pub p_cost: u32,
    pub salt: [u8; 16],
}

impl KdfParams {
    /// 256 MiB, 3 passes, 1 lane.
    ///
    /// O piso do OWASP (19 MiB) é calibrado para servidor que autentica
    /// milhares de vezes por segundo. Aqui o custo é pago uma vez por
    /// desbloqueio, e o cabeçalho remoto dá ao atacante um alvo para dicionário
    /// offline, então vale gastar. `p=1` porque o crate `argon2` 0.5 roda as
    /// lanes em sequência: subir `p` custaria tempo sem ganhar paralelismo.
    #[cfg(not(test))]
    pub fn recommended(salt: [u8; 16]) -> Self {
        Self {
            m_cost: 256 * 1024,
            t_cost: 3,
            p_cost: 1,
            salt,
        }
    }

    /// Perfil barato para a suite de testes.
    ///
    /// Sem isto cada `init` custaria um Argon2 de 256 MiB e a suite levaria
    /// minutos. O piso real continua coberto por teste proprio.
    #[cfg(test)]
    pub fn recommended(salt: [u8; 16]) -> Self {
        Self {
            m_cost: 8,
            t_cost: 1,
            p_cost: 1,
            salt,
        }
    }

    /// Recusa parâmetros abaixo do piso. Sem isto, quem escreve no cabeçalho
    /// poderia baixar o custo para 8 KiB e tornar o dicionário trivial — e o
    /// cabeçalho remoto fica numa pasta do Drive que não controlamos.
    fn validated(&self) -> Result<Params> {
        self.check_floor()?;
        Params::new(self.m_cost, self.t_cost, self.p_cost, Some(32))
            .map_err(|error| anyhow!("Parametros Argon2id invalidos: {}", error))
    }

    /// Piso aceito pelo cliente. Em teste o piso é dispensado, mas a regra
    /// continua coberta por `rejects_weakened_kdf_params`.
    #[cfg(not(test))]
    fn check_floor(&self) -> Result<()> {
        self.enforce_floor()
    }

    #[cfg(test)]
    fn check_floor(&self) -> Result<()> {
        Ok(())
    }

    pub(crate) fn enforce_floor(&self) -> Result<()> {
        const MIN_M_COST: u32 = 64 * 1024;
        const MIN_T_COST: u32 = 2;

        if self.m_cost < MIN_M_COST || self.t_cost < MIN_T_COST {
            return Err(anyhow!(
                "Parametros de KDF abaixo do minimo aceito (m={} KiB, t={})",
                self.m_cost,
                self.t_cost
            ));
        }
        Ok(())
    }
}

/// Deriva do segredo do usuário a chave que apenas DESEMBRULHA a chave mestra.
///
/// Ela nunca cifra dado: é isso que torna a troca de senha barata e segura.
/// Trocar a senha reembrulha 32 bytes no cabeçalho; antes, era preciso
/// recifrar o cofre inteiro, e recifrar pela metade foi o que corrompia o
/// cofre.
pub(crate) fn derive_wrapping_key(password: &str, kdf: &KdfParams) -> Result<Zeroizing<[u8; 32]>> {
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, kdf.validated()?);

    let mut key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password.as_bytes(), &kdf.salt, key.as_mut())
        .map_err(|error| anyhow!("Falha ao derivar chave via Argon2id: {}", error))?;
    Ok(key)
}

/// Subchave por domínio, para que nenhuma chave cifre dois tipos de coisa.
///
/// Sem isto, a mesma chave cifrava arquivo local, diário e objeto remoto, e
/// nada impedia apresentar um ao decifrador do outro.
pub(crate) fn subkey(master: &[u8; 32], domain: KeyDomain) -> Zeroizing<[u8; 32]> {
    let hkdf = Hkdf::<Sha256>::new(None, master);
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf.expand(domain.info(), out.as_mut())
        .expect("HKDF de 32 bytes nunca excede o limite de saida");
    out
}

/// Para que servem as subchaves. O rótulo entra no HKDF, então mudar um texto
/// aqui invalida os arquivos daquele domínio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyDomain {
    /// Arquivos `.bin` do cofre no disco.
    LocalFile,
    /// `mutations.bin`, o diário local.
    Journal,
    /// Lotes e snapshots publicados no Drive.
    RemoteObject,
}

impl KeyDomain {
    fn info(&self) -> &'static [u8] {
        match self {
            KeyDomain::LocalFile => b"openptl/v1/local-file",
            KeyDomain::Journal => b"openptl/v1/journal",
            KeyDomain::RemoteObject => b"openptl/v1/remote-object",
        }
    }
}

/// Dados associados: amarram o ciphertext ao lugar a que ele pertence.
///
/// Sem AAD, trocar `<idA>.bin` por `<idB>.bin` passava despercebido, e o
/// conteúdo ainda era rebatizado com o id do nome. Com AAD, o arquivo só
/// decifra no cofre, no tipo e no id corretos.
pub(crate) fn file_aad(vault_id: &str, kind: &str, record_id: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(vault_id.len() + kind.len() + record_id.len() + 24);
    aad.extend_from_slice(b"openptl/v1|");
    aad.extend_from_slice(vault_id.as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(kind.as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(record_id.as_bytes());
    aad
}

/// Embrulha a chave mestra com a chave derivada da senha.
///
/// Os parâmetros do KDF entram como AAD: baixar `m_cost` no arquivo passa a
/// invalidar o embrulho em vez de baratear o ataque.
pub(crate) fn wrap_master_key(
    wrapping_key: &[u8; 32],
    master: &[u8; 32],
    kdf: &KdfParams,
) -> Result<WrappedKey> {
    let nonce = random_nonce();
    let cipher = XChaCha20Poly1305::new(wrapping_key.into());
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: master.as_ref(),
                aad: &kdf_aad(kdf),
            },
        )
        .map_err(|_| anyhow!("Falha ao embrulhar a chave mestra"))?;

    Ok(WrappedKey { nonce, ciphertext })
}

/// Desembrulha a chave mestra. O AEAD falhando É a verificação da senha: não há
/// verificador separado em disco, e por isso nada derivado da chave vaza no
/// cabeçalho que sobe para o Drive.
pub(crate) fn unwrap_master_key(
    wrapping_key: &[u8; 32],
    wrapped: &WrappedKey,
    kdf: &KdfParams,
) -> Result<Zeroizing<[u8; 32]>> {
    let cipher = XChaCha20Poly1305::new(wrapping_key.into());
    let plaintext = cipher
        .decrypt(
            XNonce::from_slice(&wrapped.nonce),
            Payload {
                msg: wrapped.ciphertext.as_ref(),
                aad: &kdf_aad(kdf),
            },
        )
        .map_err(|_| anyhow!("Senha mestre invalida"))?;

    if plaintext.len() != 32 {
        return Err(anyhow!("Chave mestra com tamanho invalido"));
    }

    let mut master = Zeroizing::new([0u8; 32]);
    master.copy_from_slice(&plaintext);
    Ok(master)
}

fn kdf_aad(kdf: &KdfParams) -> Vec<u8> {
    let mut aad = Vec::with_capacity(64);
    aad.extend_from_slice(b"openptl/v1/kdf|");
    aad.extend_from_slice(&kdf.m_cost.to_le_bytes());
    aad.extend_from_slice(&kdf.t_cost.to_le_bytes());
    aad.extend_from_slice(&kdf.p_cost.to_le_bytes());
    aad.extend_from_slice(&kdf.salt);
    aad
}

pub(crate) fn random_master_key() -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(key.as_mut());
    key
}

pub(crate) fn random_salt() -> [u8; 16] {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    salt
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}

pub(crate) fn encode_bin<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    bincode::serde::encode_to_vec(value, bincode::config::standard())
        .map_err(|error| anyhow!("Falha ao serializar binario: {}", error))
}

pub(crate) fn decode_bin<T: DeserializeOwned>(bytes: &[u8], context: &str) -> Result<T> {
    bincode::serde::decode_from_slice(bytes, bincode::config::standard())
        .map(|(value, _)| value)
        .map_err(|error| anyhow!("{}: {}", context, error))
}

pub(crate) fn read_bin_file<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let raw = fs::read(path).with_context(|| format!("Falha ao ler arquivo {}", path.display()))?;
    decode_bin(&raw, &format!("Falha ao decodificar {}", path.display()))
}

pub(crate) fn write_bin_file<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let data = encode_bin(value)?;
    write_atomic(path, &data)
}

/// Nonce sempre aleatório.
///
/// A versão anterior derivava o nonce do próprio conteúdo, o que revelava
/// quando dois arquivos guardavam a mesma coisa e não sobreviveria ao log de
/// mutações, onde lotes distintos podem ter conteúdo igual.
pub(crate) fn random_nonce() -> [u8; 24] {
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    nonce
}

/// Cifra um arquivo do cofre. `aad` amarra o conteúdo ao cofre, ao tipo e ao
/// id: sem ele, trocar um `.bin` por outro passava despercebido.
pub(crate) fn encrypt_bin_payload<T: Serialize>(
    payload: &T,
    key: &[u8; 32],
    aad: &[u8],
    updated_at: i64,
) -> Result<EncryptedBin> {
    let plaintext = encode_bin(payload)?;
    let nonce = random_nonce();

    let cipher = XChaCha20Poly1305::new(key.into());
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext.as_ref(),
                aad,
            },
        )
        .map_err(|_| anyhow!("Falha ao criptografar payload"))?;

    Ok(EncryptedBin {
        version: CURRENT_STORAGE_VERSION,
        nonce,
        ciphertext,
        updated_at,
    })
}

pub(crate) fn decrypt_bin_payload<T: DeserializeOwned>(
    file: &EncryptedBin,
    key: &[u8; 32],
    aad: &[u8],
    context_message: &str,
) -> Result<T> {
    if file.version != CURRENT_STORAGE_VERSION {
        return Err(anyhow!(
            "Versao de arquivo nao suportada. Atual: {}, encontrada: {}",
            CURRENT_STORAGE_VERSION,
            file.version
        ));
    }

    let cipher = XChaCha20Poly1305::new(key.into());
    let plaintext = cipher
        .decrypt(
            XNonce::from_slice(&file.nonce),
            Payload {
                msg: file.ciphertext.as_ref(),
                aad,
            },
        )
        .map_err(|_| anyhow!("Falha ao descriptografar {}", context_message))?;

    decode_bin(
        &plaintext,
        &format!("Falha ao decodificar {}", context_message),
    )
}

/// Envelope dos objetos que vão para o Drive: `[nonce 24][ciphertext]`.
///
/// O corpo é JSON, não bincode: lotes e snapshots atravessam versões
/// diferentes do aplicativo, e um formato posicional faria um campo novo
/// invalidar o histórico já publicado pelos outros aparelhos.
///
/// A chave aqui é a subchave `RemoteObject`, nunca a mestra: assim o decifrador
/// de arquivo local não aceita um objeto remoto, nem o contrário.
pub fn encrypt_remote_blob<T: Serialize>(
    payload: &T,
    key: &[u8; 32],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let plaintext = serde_json::to_vec(payload).context("Falha ao serializar objeto remoto")?;
    let nonce = random_nonce();

    let cipher = XChaCha20Poly1305::new(key.into());
    let ciphertext = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext.as_ref(),
                aad,
            },
        )
        .map_err(|_| anyhow!("Falha ao criptografar objeto remoto"))?;

    let mut out = Vec::with_capacity(nonce.len() + ciphertext.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn decrypt_remote_blob<T: DeserializeOwned>(
    bytes: &[u8],
    key: &[u8; 32],
    aad: &[u8],
) -> Result<T> {
    if bytes.len() <= 24 {
        return Err(anyhow!("Objeto remoto truncado"));
    }
    let (nonce, ciphertext) = bytes.split_at(24);

    let cipher = XChaCha20Poly1305::new(key.into());
    let plaintext = cipher
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| anyhow!("Falha ao descriptografar objeto remoto"))?;
    serde_json::from_slice(&plaintext).context("Falha ao decodificar objeto remoto")
}

pub(crate) fn normalize_bin_file_name(input: &str) -> Result<String> {
    let value = input.trim();
    if value.is_empty() {
        return Err(anyhow!("Nome de arquivo vazio"));
    }
    if value.contains('/') || value.contains('\\') {
        return Err(anyhow!("Nome de arquivo invalido"));
    }
    if !is_bin_file_name(value) {
        return Err(anyhow!("Apenas arquivos .bin sao permitidos"));
    }
    Ok(value.to_string())
}

pub(crate) fn is_bin_file_name(name: &str) -> bool {
    name.to_ascii_lowercase()
        .ends_with(&format!(".{}", STORAGE_FILE_EXTENSION))
}

pub(crate) fn hex_to_bytes(input: &str) -> Result<Vec<u8>> {
    let clean = input.trim();
    if !clean.len().is_multiple_of(2) {
        return Err(anyhow!("Hex invalido"));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    let bytes = clean.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let chunk = std::str::from_utf8(&bytes[i..i + 2]).context("Hex invalido")?;
        let value = u8::from_str_radix(chunk, 16).context("Hex invalido")?;
        out.push(value);
    }
    Ok(out)
}

pub(crate) fn touch_local_change(payload: &mut VaultPayload) {
    payload.sync.last_local_change = Utc::now().timestamp();
}

pub(crate) fn normalize_option(input: Option<String>) -> Option<String> {
    input
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// AAD dos objetos publicados no Drive.
///
/// Separa lote de snapshot por desenho, e não por acaso do formato JSON: antes,
/// só não se confundiam porque as structs eram diferentes. Também amarra o
/// objeto ao cofre, então um lote de outro cofre não decifra.
pub fn remote_aad(vault_id: &str, kind: RemoteObjectKind) -> Vec<u8> {
    let mut aad = Vec::with_capacity(vault_id.len() + 32);
    aad.extend_from_slice(b"openptl/v1/remote|");
    aad.extend_from_slice(vault_id.as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(kind.label());
    aad
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteObjectKind {
    Batch,
    Snapshot,
}

impl RemoteObjectKind {
    fn label(&self) -> &'static [u8] {
        match self {
            RemoteObjectKind::Batch => b"batch",
            RemoteObjectKind::Snapshot => b"snapshot",
        }
    }
}

/// Grava substituindo o arquivo de forma atômica: temporário, `fsync`, rename.
///
/// `fs::write` trunca e escreve no lugar. Uma queda no meio deixava o arquivo
/// pela metade; no caso do `mutations.bin` isso é especialmente ruim, porque a
/// leitura passa a falhar e, como `persist` termina em `capture_mutations`,
/// todo salvamento seguinte devolve erro. Pior: se o arquivo sumir, o diário
/// renasce com `device_id` novo e estado vazio, e o próximo salvamento
/// republica o cofre inteiro com marcas novas, vencendo edições concorrentes
/// dos outros aparelhos.
///
/// O `fsync` do diretório também importa: sem ele o rename pode não sobreviver
/// a uma queda de energia em alguns sistemas de arquivo.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("Caminho sem diretorio: {}", path.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Falha ao criar diretorio {}", parent.display()))?;

    let name = path
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "arquivo".to_string());
    let temp = parent.join(format!(".{}.{}.tmp", name, uuid::Uuid::new_v4()));

    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();

    if let Err(error) = written {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("Falha ao escrever {}", temp.display()));
    }

    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("Falha ao publicar {}", path.display()));
    }

    // Falhar aqui não invalida o conteúdo já renomeado, então não é erro.
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}
