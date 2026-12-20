//! Serialization and writing of the vault's files.
//!
//! Separate from `crypto` because it is not cryptography: it is the positional
//! format in bincode, reading and atomic writing.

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
        .map_err(|error| anyhow!("Failed to serialize binary: {}", error))
}

pub(crate) fn decode_bin<T: DeserializeOwned>(bytes: &[u8], context: &str) -> Result<T> {
    bincode::serde::decode_from_slice(bytes, bincode::config::standard())
        .map(|(value, _)| value)
        .map_err(|error| anyhow!("{}: {}", context, error))
}

pub(crate) fn read_bin_file<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let raw = fs::read(path).with_context(|| format!("Failed to read file {}", path.display()))?;
    decode_bin(&raw, &format!("Failed to decode {}", path.display()))
}

pub(crate) fn write_bin_file<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let data = encode_bin(value)?;
    write_atomic(path, &data)
}

pub(crate) fn normalize_bin_file_name(input: &str) -> Result<String> {
    let value = input.trim();
    if value.is_empty() {
        return Err(anyhow!("Empty file name"));
    }
    if value.contains('/') || value.contains('\\') {
        return Err(anyhow!("Invalid file name"));
    }
    if !is_bin_file_name(value) {
        return Err(anyhow!("Only .bin files are allowed"));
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
        return Err(anyhow!("Invalid hex"));
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    let bytes = clean.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let chunk = std::str::from_utf8(&bytes[i..i + 2]).context("Invalid hex")?;
        let value = u8::from_str_radix(chunk, 16).context("Invalid hex")?;
        out.push(value);
    }
    Ok(out)
}

/// Writes by replacing the file atomically: temporary, `fsync`, rename.
///
/// `fs::write` truncates and writes in place. A crash halfway left the file
/// half written; for `mutations.bin` that is especially bad, because
/// reading starts to fail and, since `persist` ends in `capture_mutations`,
/// every later save returns an error. Worse: if the file vanishes, the journal
/// is reborn with a new `device_id` and empty state, and the next save
/// republishes the whole vault with new stamps, beating concurrent edits
/// from the other devices.
///
/// The directory `fsync` matters too: without it the rename may not survive
/// a power failure on some file systems.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("Path has no directory: {}", path.display()))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create directory {}", parent.display()))?;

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
        return Err(error).with_context(|| format!("Failed to write {}", temp.display()));
    }

    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error).with_context(|| format!("Failed to publish {}", path.display()));
    }

    // Failing here does not invalidate the content already renamed, so it is not an error.
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Like `normalize_option`, for a secret.
pub(crate) fn normalize_secret(input: Option<SecretString>) -> Option<SecretString> {
    input
        .map(|value| SecretString::from(value.expose().trim()))
        .filter(|value| !value.is_empty())
}
