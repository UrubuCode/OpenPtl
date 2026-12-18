//! Serialização e gravação dos arquivos do cofre.
//!
//! Separado de `crypto` porque não é criptografia: é o formato posicional
//! em bincode, a leitura e a gravação atômica.

use super::*;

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

/// Como `normalize_option`, para segredo.
pub(crate) fn normalize_secret(input: Option<SecretString>) -> Option<SecretString> {
    input
        .map(|value| SecretString::from(value.expose().trim()))
        .filter(|value| !value.is_empty())
}
