//! Brings in the data that Termius keeps on this computer.
//!
//! Termius does not export. The records live in an IndexedDB, with the sensitive
//! fields encrypted by a key it puts in the system's credential store.
//! Here we only read: nothing of Termius is altered, and nothing that is opened goes
//! to disk or to the journal.

mod convert;
mod indexeddb;
mod leveldb;
mod plan;

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use crypto_secretbox::{aead::Aead, KeyInit, XSalsa20Poly1305};
use serde_json::Value;
use zeroize::Zeroizing;

#[cfg(test)]
pub use convert::tests::write_sample;
pub use convert::Found;
#[cfg(test)]
pub use convert::FoundHost;
use indexeddb::Databases;
pub use plan::{plan, Existing, Plan, PlannedHost};

/// Version of the cipher envelope that we know.
const SEALED: u8 = 4;
/// Header, nonce and authentication: anything smaller than this is not an encrypted field.
const MIN_SEALED: usize = 2 + 24 + 16;

/// The data folder, if there is Termius on this computer.
pub fn folder() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(rehearsal) = rehearsal() {
        return Some(rehearsal).filter(|data| data.join("CURRENT").is_file());
    }
    let root = directories::BaseDirs::new()?.config_dir().join("Termius");
    let data = root.join("IndexedDB/file__0.indexeddb.leveldb");
    data.join("CURRENT").is_file().then_some(data)
}

/// In a rehearsal with a disposable vault, fake data: neither the folder nor the key of
/// the real Termius are touched.
#[cfg(debug_assertions)]
fn rehearsal() -> Option<PathBuf> {
    let dir = std::env::var_os("OPENPTL_E2E_DIR")?;
    Some(PathBuf::from(dir).join("termius"))
}

/// Reads everything. Takes a moment and touches the system's credential store.
pub fn read(folder: &Path) -> Result<Found> {
    ensure_closed(folder)?;
    let key = Key::from_system()?;
    read_with(folder, &key)
}

fn read_with(folder: &Path, key: &Key) -> Result<Found> {
    convert::convert(&Databases::open(folder)?, key)
}

/// When open, Termius may be in the middle of a write. LevelDB holds this
/// file while it is in use, and on Windows that prevents even reading.
fn ensure_closed(folder: &Path) -> Result<()> {
    let lock = folder.join("LOCK");
    if lock.exists() && std::fs::File::open(&lock).is_err() {
        return Err(anyhow!("Close Termius before importing."));
    }
    Ok(())
}

struct Key(XSalsa20Poly1305);

impl Key {
    fn new(encoded: &str) -> Result<Self> {
        let bytes = Zeroizing::new(STANDARD.decode(encoded.trim())?);
        let cipher = XSalsa20Poly1305::new_from_slice(&bytes);
        Ok(Self(cipher.map_err(|_| anyhow!("length"))?))
    }

    fn from_system() -> Result<Self> {
        #[cfg(debug_assertions)]
        if let Some(rehearsal) = rehearsal() {
            return Self::new(&std::fs::read_to_string(rehearsal.join("chave"))?);
        }
        let stored = system_secret().context(
            "Could not find the Termius key on this computer. Open Termius once and close it.",
        )?;
        Self::new(&stored).map_err(|_| anyhow!("The Termius key is in an unknown format."))
    }

    /// The text of a field. A field that is not encrypted comes back as it is.
    fn open(&self, value: &Value) -> Result<Zeroizing<String>> {
        let text = value.as_str().unwrap_or_default();
        let sealed = STANDARD.decode(text).unwrap_or_default();
        if sealed.first() != Some(&SEALED) || sealed.len() < MIN_SEALED {
            return Ok(Zeroizing::new(text.to_string()));
        }
        let nonce = crypto_secretbox::Nonce::from_slice(&sealed[2..26]);
        let plain = self.0.decrypt(nonce, &sealed[26..]);
        let plain = plain.map_err(|_| anyhow!("A Termius field did not open"))?;
        Ok(Zeroizing::new(String::from_utf8(plain)?))
    }
}

/// `keytar`, which Termius uses, writes UTF-8 bytes; `keyring` reads them as
/// UTF-16. Undoing the read gives back the exact bytes: the key is base64, and two
/// ASCII characters together always form a valid UTF-16 unit.
#[cfg(windows)]
fn system_secret() -> Result<Zeroizing<String>> {
    // The credential is named by Termius, not by us: `Termius/localKey`,
    // where our own entries are named `{user}.{service}` by default. So the
    // name has to be stated, and `keyring` 4 states it with a modifier --
    // `new_with_target` is gone. Going through `keyring_core` means asking
    // `keyring` for the platform store first: it installs one on first use,
    // and without that there is no store to build an entry in.
    keyring::Entry::store_status()
        .as_ref()
        .map_err(|error| anyhow!("The keychain is unavailable: {error}"))?;
    let named = std::collections::HashMap::from([("target", "Termius/localKey")]);
    let entry = keyring_core::Entry::new_with_modifiers("Termius", "localKey", &named)?;
    let misread = Zeroizing::new(entry.get_password()?);
    let bytes: Vec<u8> = misread.encode_utf16().flat_map(u16::to_le_bytes).collect();
    Ok(Zeroizing::new(String::from_utf8(bytes)?))
}

#[cfg(target_os = "macos")]
fn system_secret() -> Result<Zeroizing<String>> {
    let entry = keyring::Entry::new("Termius", "localKey")?;
    Ok(Zeroizing::new(entry.get_password()?))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_secret() -> Result<Zeroizing<String>> {
    Err(anyhow!(
        "Importing from Termius does not work on this system yet"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rehearsal with the real data of this machine. Only prints counts.
    #[test]
    #[ignore = "reads the installed Termius"]
    fn the_real_data_of_this_machine_is_readable() {
        let found = read(&folder().expect("Termius")).expect("read");
        let with = |test: fn(&FoundHost) -> bool| found.hosts.iter().filter(|h| test(h)).count();
        println!(
            "servers {} | with password {} | with key {} | without credential {} | without user {} | port other than 22: {}",
            found.hosts.len(),
            with(|h| h.password.is_some()),
            with(|h| h.key.is_some()),
            with(|h| h.password.is_none() && h.key.is_none()),
            with(|h| h.username.is_empty()),
            with(|h| h.port != 22),
        );
        let folders: std::collections::BTreeSet<_> =
            found.hosts.iter().map(|host| &host.group).collect();
        println!(
            "inside a group {} | different groups {} | levels {}",
            with(|h| !h.group.is_empty()),
            folders.iter().filter(|path| !path.is_empty()).count(),
            folders.iter().map(|path| path.len()).max().unwrap_or(0),
        );
        println!(
            "keys {} (with passphrase {}) | trusted {} | unreadable {} | password left aside {}",
            found.keys.len(),
            found
                .keys
                .values()
                .filter(|key| key.passphrase.is_some())
                .count(),
            found.trusted.len(),
            found.unreadable,
            found.dropped_passwords,
        );
        for key in found.keys.values() {
            let frase = key.passphrase.as_ref().map(|text| text.expose());
            let opened = russh::keys::decode_secret_key(key.private_key.expose(), frase);
            println!("private key opens: {}", opened.is_ok());
        }
    }
}
