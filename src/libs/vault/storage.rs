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

/// Decodes a whole payload, and refuses one that does not end where the
/// struct does.
///
/// The leftover check is the point. bincode is positional, so a file written
/// by a build with one more field decodes PERFECTLY on a build with one
/// fewer: every known field lands, the new one is left in the buffer, and
/// `decode_from_slice` throws the byte count away. The older build then reads
/// a valid-looking value with the tail missing — for a list, an empty list.
///
/// That silence is what makes it dangerous. `capture_mutations` would see no
/// records, emit the deletion of all of them, and the other devices would
/// lose what this one merely could not parse. Files that keep a log fallback,
/// like `groups.bin` and `connection_options.bin`, never reached it, because
/// nothing had failed.
pub(crate) fn decode_bin<T: DeserializeOwned>(bytes: &[u8], context: &str) -> Result<T> {
    let (value, read) = bincode::serde::decode_from_slice(bytes, bincode::config::standard())
        .map_err(|error| anyhow!("{}: {}", context, error))?;
    if read != bytes.len() {
        return Err(anyhow!(
            "{}: {} bytes left over, so this was written by a newer version",
            context,
            bytes.len() - read
        ));
    }
    Ok(value)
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

#[cfg(test)]
mod decode_tests {
    use super::*;

    #[derive(serde::Serialize)]
    struct Later {
        version: u32,
        items: Vec<String>,
        added_later: String,
    }

    #[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
    struct Now {
        version: u32,
        items: Vec<String>,
    }

    /// The defect this check exists for.
    ///
    /// Without it, the payload below decodes as `{ version: 1, items: [] }` —
    /// a perfectly valid value with every item gone, and no error anywhere.
    /// The next capture would then tell every other device to delete them.
    #[test]
    fn a_payload_from_a_newer_version_is_refused_instead_of_truncated() {
        let later = encode_bin(&Later {
            version: 1,
            items: vec!["a".into(), "b".into()],
            added_later: "x".into(),
        })
        .expect("encode");

        let refused = decode_bin::<Now>(&later, "payload");
        assert!(
            refused.is_err(),
            "a newer payload decoded silently: {:?}",
            refused.unwrap()
        );
    }

    #[test]
    fn a_payload_of_this_version_still_decodes() {
        let now = Now {
            version: 1,
            items: vec!["a".into()],
        };
        let bytes = encode_bin(&now).expect("encode");
        assert_eq!(decode_bin::<Now>(&bytes, "payload").expect("decode"), now);
    }
}
