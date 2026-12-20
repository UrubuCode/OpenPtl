//! Second wrapper of the master key, opened by a Ledger signature.
//!
//! The Ledger's Ethereum app signs a fixed message on a reserved path; the
//! signature is deterministic, goes through HKDF and becomes the key that wraps the
//! SAME master key that the password wraps in `openptl.bin`. It lives in
//! `ledger.bin`, a file of its own, so as not to touch the positional header.
//!
//! The password always remains valid. The Ledger is a shortcut: `ledger.bin` never
//! exists without `openptl.bin`, changing the password does not touch it, and deleting it only
//! removes the shortcut.
//!
//! KNOWN LIMITATION (the same as in the audit of the `chaves` vault): the signature
//! of a fixed message is a STATIC secret. The device does no real
//! challenge-response — whoever captures those 64 bytes once (process memory,
//! a site that convinces the owner to sign the same text) opens the
//! vault forever, without the Ledger, as long as they have the `ledger.bin`. Mitigation:
//! the message carries the vault id and a random salt stored in `ledger.bin`,
//! so one vault's signature is no good for another or for `chaves`, and
//! disabling and re-enabling draws a new salt, which retires the old
//! signature. The `ledger.bin` also never goes up to Drive.

use super::*;
use crate::constants::LEDGER_FILE_NAME;

/// Path reserved for the vault, the same as `chaves`. Do not keep funds on it.
pub const LEDGER_DERIVATION_PATH: &str = "44'/60'/7777'/0/0";

const LEDGER_BIN_VERSION: u32 = 1;
const LEDGER_SALT_LEN: usize = 16;

/// Contents of `ledger.bin`. It is not encrypted, but every field goes into the AAD or into
/// the key derivation: tampering with any one invalidates the wrapper.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct LedgerBin {
    pub(super) version: u32,
    /// Derivation path used for the signature.
    pub(super) path: String,
    /// Ethereum address of that path, so the owner recognizes the wallet.
    pub(super) address: String,
    /// Random salt: goes into the signed message and into the HKDF.
    pub(super) salt: [u8; LEDGER_SALT_LEN],
    pub(super) wrapped_key: WrappedKey,
    pub(super) created_at: i64,
}

/// What the Ledger needs to sign for a vault.
///
/// It exists as a separate value because the signature happens OUTSIDE the vault: the
/// device takes up to two minutes waiting for the owner, and holding the vault during
/// that would freeze the rest of the application.
#[derive(Debug, Clone)]
pub struct LedgerChallenge {
    pub path: String,
    pub message: String,
    vault_id: String,
    salt: [u8; LEDGER_SALT_LEN],
    /// Session in which the password was checked; only exists when enabling.
    session: Option<uuid::Uuid>,
}

/// Summary of `ledger.bin` for the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerInfo {
    pub path: String,
    pub address: String,
}

impl VaultManager {
    fn ledger_path(&self) -> PathBuf {
        self.storage_root.join(LEDGER_FILE_NAME)
    }

    /// Does the vault have a Ledger wrapper?
    pub fn ledger_enabled(&self) -> bool {
        self.vault_initialized() && self.ledger_path().exists()
    }

    pub fn ledger_info(&self) -> Result<Option<LedgerInfo>> {
        if !self.ledger_enabled() {
            return Ok(None);
        }
        let file = self.read_ledger_file()?;
        Ok(Some(LedgerInfo {
            path: file.path,
            address: file.address,
        }))
    }

    /// First step of activation: checks the password and draws the challenge.
    ///
    /// The password is required even with the vault open: enabling creates a second
    /// way to open it, and that must not be doable by whoever merely found the
    /// application unlocked.
    pub fn ledger_begin_enable(&self, password: &str) -> Result<LedgerChallenge> {
        self.verify_master_password(password)?;
        let session = self.session_id()?;

        let mut salt = [0u8; LEDGER_SALT_LEN];
        OsRng.fill_bytes(&mut salt);
        let vault_id = self.vault_id();
        Ok(LedgerChallenge {
            path: LEDGER_DERIVATION_PATH.to_string(),
            message: ledger_message(&vault_id, &salt),
            vault_id,
            salt,
            session: Some(session),
        })
    }

    /// Second step: wraps the master key with the signature and writes
    /// `ledger.bin`. Refuses if the vault was locked or switched since the challenge.
    pub fn ledger_enable(
        &mut self,
        challenge: &LedgerChallenge,
        address: &str,
        signature: &[u8; 64],
    ) -> Result<LedgerInfo> {
        self.assert_unlocked()?;
        if challenge.vault_id != self.vault_id() || challenge.session != Some(self.session_id()?) {
            return Err(anyhow!(
                "The vault changed during Ledger activation. Try again."
            ));
        }

        let mut file = LedgerBin {
            version: LEDGER_BIN_VERSION,
            path: challenge.path.clone(),
            address: address.to_string(),
            salt: challenge.salt,
            wrapped_key: WrappedKey {
                nonce: [0u8; 24],
                ciphertext: Vec::new(),
            },
            created_at: Utc::now().timestamp(),
        };
        let key = ledger_wrapping_key(signature, &challenge.vault_id, &file);
        let master = self.current_master()?;
        file.wrapped_key = seal_master_key(&key, &master, &ledger_aad(&challenge.vault_id, &file))?;

        write_bin_file(&self.ledger_path(), &file)?;
        Ok(LedgerInfo {
            path: file.path,
            address: file.address,
        })
    }

    /// What to ask the Ledger in order to open this vault. Works while locked.
    pub fn ledger_challenge(&self) -> Result<LedgerChallenge> {
        if !self.ledger_enabled() {
            return Err(anyhow!("This vault has no Ledger configured"));
        }
        let file = self.read_ledger_file()?;
        let vault_id = self.vault_id();
        Ok(LedgerChallenge {
            message: ledger_message(&vault_id, &file.salt),
            path: file.path,
            vault_id,
            salt: file.salt,
            session: None,
        })
    }

    /// Opens the vault with the Ledger signature.
    ///
    /// As with the password, the AEAD failing IS the check: a signature from another
    /// wallet, from another vault or a tampered `ledger.bin` fall into the same
    /// error, without saying which it was.
    pub fn unlock_with_ledger(
        &mut self,
        challenge: &LedgerChallenge,
        signature: &[u8; 64],
    ) -> Result<VaultStatus> {
        if self.runtime.unlocked {
            return Err(anyhow!("The vault is already open"));
        }
        if !self.ledger_enabled() {
            return Err(anyhow!("This vault has no Ledger configured"));
        }
        let header = self.read_supported_header()?;
        let file = self.read_ledger_file()?;
        let vault_id = self.vault_id();
        if challenge.vault_id != vault_id || challenge.salt != file.salt {
            return Err(anyhow!(
                "The vault changed while the Ledger was signing. Try again."
            ));
        }

        let key = ledger_wrapping_key(signature, &vault_id, &file);
        let master = open_master_key(&key, &file.wrapped_key, &ledger_aad(&vault_id, &file))
            .map_err(|_| anyhow!("This Ledger's signature does not open the vault"))?;
        self.open_with_master(master, &header)
    }

    /// Removes the Ledger shortcut. The password keeps opening the vault.
    pub fn ledger_disable(&mut self) -> Result<()> {
        self.assert_unlocked()?;
        let path = self.ledger_path();
        if path.exists() {
            fs::remove_file(&path)
                .with_context(|| format!("Failed to remove file {}", path.display()))?;
        }
        Ok(())
    }

    fn read_ledger_file(&self) -> Result<LedgerBin> {
        let file: LedgerBin = read_bin_file(&self.ledger_path())?;
        if file.version != LEDGER_BIN_VERSION {
            return Err(anyhow!(
                "Unsupported ledger.bin version. Current: {}, found: {}",
                LEDGER_BIN_VERSION,
                file.version
            ));
        }
        Ok(file)
    }

    fn session_id(&self) -> Result<uuid::Uuid> {
        self.runtime
            .session
            .as_ref()
            .map(|session| session.id)
            .ok_or_else(|| anyhow!("Vault is locked. Unlock it to continue."))
    }
}

/// Text shown on the Ledger screen. ASCII only, which is what the device
/// shows without asking for "blind signing". The Portuguese wording below is part
/// of what gets signed and so of the derived key: changing it locks out every vault already enabled.
fn ledger_message(vault_id: &str, salt: &[u8; LEDGER_SALT_LEN]) -> String {
    format!(
        "OpenPtl: abrir o cofre {} (v1, sal {}). Assinar isto NAO move fundos.",
        vault_id,
        to_hex(salt)
    )
}

/// Key that wraps the master key, derived from the signature by HKDF-SHA256.
///
/// The label separates it from any other use of the same signature — including from
/// `chaves`, which uses `chaves-ledger-v1` — and binds the key to the vault and to the
/// path.
fn ledger_wrapping_key(
    signature: &[u8; 64],
    vault_id: &str,
    file: &LedgerBin,
) -> Zeroizing<[u8; 32]> {
    let mut info = Vec::with_capacity(vault_id.len() + file.path.len() + 32);
    info.extend_from_slice(b"openptl/v1/ledger-wrap|");
    info.extend_from_slice(vault_id.as_bytes());
    info.push(b'|');
    info.extend_from_slice(file.path.as_bytes());

    let hkdf = Hkdf::<Sha256>::new(Some(&file.salt), signature);
    let mut key = Zeroizing::new([0u8; 32]);
    hkdf.expand(&info, key.as_mut())
        .expect("A 32-byte HKDF never exceeds the output limit");
    key
}

/// AAD of the wrapper: everything `ledger.bin` keeps in the clear, plus the vault.
///
/// It plays the role the KDF parameters play in the password wrapper. It cannot
/// be literally the same AAD: that one contains the Argon2 salt, which changes on
/// every password change, and a password change cannot break the Ledger.
fn ledger_aad(vault_id: &str, file: &LedgerBin) -> Vec<u8> {
    let mut aad = Vec::with_capacity(vault_id.len() + file.path.len() + file.address.len() + 64);
    aad.extend_from_slice(b"openptl/v1/ledger|");
    aad.extend_from_slice(&file.version.to_le_bytes());
    for field in [vault_id, &file.path, &file.address] {
        aad.extend_from_slice(&(field.len() as u32).to_le_bytes());
        aad.extend_from_slice(field.as_bytes());
    }
    aad.extend_from_slice(&file.salt);
    aad.extend_from_slice(&file.created_at.to_le_bytes());
    aad
}
