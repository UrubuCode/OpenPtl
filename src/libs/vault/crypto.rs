use super::*;

/// Argon2id parameters, stored in the header and authenticated by the AEAD that
/// wraps the master key.
///
/// They live in the file, rather than fixed in the code, so that hardening the KDF later
/// does not require breaking the format: an old vault opens with its own parameters and
/// is rewrapped with the new ones on the next password change.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    /// Memory in KiB.
    pub m_cost: u32,
    /// Number of passes.
    pub t_cost: u32,
    /// Lanes.
    pub p_cost: u32,
    pub salt: [u8; 16],
}

impl KdfParams {
    /// 256 MiB, 3 passes, 1 lane.
    ///
    /// The OWASP floor (19 MiB) is calibrated for a server that authenticates
    /// thousands of times per second. Here the cost is paid once per
    /// unlock, and the remote header gives an attacker a target for an offline
    /// dictionary, so it is worth spending. `p=1` because the `argon2` 0.5 crate runs
    /// the lanes in sequence: raising `p` would cost time without gaining parallelism.
    #[cfg(not(test))]
    pub fn recommended(salt: [u8; 16]) -> Self {
        Self {
            m_cost: 256 * 1024,
            t_cost: 3,
            p_cost: 1,
            salt,
        }
    }

    /// Cheap profile for the test suite.
    ///
    /// Without it every `init` would cost a 256 MiB Argon2 and the suite would take
    /// minutes. The real floor is still covered by a test of its own.
    #[cfg(test)]
    pub fn recommended(salt: [u8; 16]) -> Self {
        Self {
            m_cost: 8,
            t_cost: 1,
            p_cost: 1,
            salt,
        }
    }

    /// Refuses parameters below the floor. Without this, whoever writes to the header
    /// could lower the cost to 8 KiB and make the dictionary trivial — and the
    /// remote header sits in a Drive folder we do not control.
    fn validated(&self) -> Result<Params> {
        self.enforce_bounds()?;
        Params::new(self.m_cost, self.t_cost, self.p_cost, Some(32))
            .map_err(|error| anyhow!("Invalid Argon2id parameters: {}", error))
    }

    /// Limits accepted for the parameters coming from the header.
    ///
    /// The floor stops whoever writes to the header — and the remote header sits
    /// in a Drive folder we do not control — from lowering the cost to 8 KiB and
    /// making the dictionary trivial.
    ///
    /// The CEILING stops the opposite: a hostile header asking Argon2id for gigabytes
    /// takes the application down for lack of memory. It always applies,
    /// in tests too.
    pub(crate) fn enforce_bounds(&self) -> Result<()> {
        // In tests the floor is lower, so the suite does not pay 256 MiB per
        // `init`. The rule is still applied: it is not switched off, it just
        // accepts a cheap profile.
        #[cfg(not(test))]
        const MIN_M_COST: u32 = 64 * 1024;
        #[cfg(test)]
        const MIN_M_COST: u32 = 8;
        #[cfg(not(test))]
        const MIN_T_COST: u32 = 2;
        #[cfg(test)]
        const MIN_T_COST: u32 = 1;

        /// 1 GiB. Above that it is denial of service, not hardening.
        const MAX_M_COST: u32 = 1024 * 1024;
        const MAX_T_COST: u32 = 16;
        const MAX_P_COST: u32 = 8;

        if self.m_cost < MIN_M_COST || self.t_cost < MIN_T_COST {
            return Err(anyhow!(
                "KDF parameters below the accepted minimum (m={} KiB, t={})",
                self.m_cost,
                self.t_cost
            ));
        }

        if self.m_cost > MAX_M_COST || self.t_cost > MAX_T_COST || self.p_cost > MAX_P_COST {
            return Err(anyhow!(
                "KDF parameters above the accepted maximum (m={} KiB, t={}, p={})",
                self.m_cost,
                self.t_cost,
                self.p_cost
            ));
        }

        Ok(())
    }
}

/// Derives from the user's secret the key that only UNWRAPS the master key.
///
/// It never encrypts data: that is what makes changing the password cheap and safe.
/// Changing the password rewraps 32 bytes in the header; before, the whole vault
/// had to be re-encrypted, and re-encrypting halfway is what corrupted the
/// vault.
///
/// The password goes in as NFC: the same "ç" can arrive composed or decomposed
/// depending on the system and the keyboard, and without normalizing, a vault created
/// on one device would not open on another.
pub(crate) fn derive_wrapping_key(password: &str, kdf: &KdfParams) -> Result<Zeroizing<[u8; 32]>> {
    use unicode_normalization::UnicodeNormalization;
    let password = Zeroizing::new(password.nfc().collect::<String>());
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, kdf.validated()?);

    let mut key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password.as_bytes(), &kdf.salt, key.as_mut())
        .map_err(|error| anyhow!("Failed to derive key via Argon2id: {}", error))?;
    Ok(key)
}

/// One subkey per domain, so that no key encrypts two kinds of thing.
///
/// Without this, the same key encrypted local files, the journal and remote
/// objects, and nothing prevented presenting one to the other's decryptor.
pub(crate) fn subkey(master: &[u8; 32], domain: KeyDomain) -> Zeroizing<[u8; 32]> {
    let hkdf = Hkdf::<Sha256>::new(None, master);
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf.expand(domain.info(), out.as_mut())
        .expect("A 32-byte HKDF never exceeds the output limit");
    out
}

/// What the subkeys are for. The label goes into the HKDF, so changing a text
/// here invalidates the files of that domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyDomain {
    /// The vault's `.bin` files on disk.
    LocalFile,
    /// `mutations.bin`, the local journal.
    Journal,
    /// Batches and snapshots published on Drive.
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

/// Associated data: they bind the ciphertext to the place it belongs to.
///
/// Without AAD, swapping `<idA>.bin` for `<idB>.bin` went unnoticed, and the
/// content was even relabelled with the id from the name. With AAD, the file only
/// decrypts in the right vault, kind and id.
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

/// Wraps the master key with the key derived from the password.
///
/// The KDF parameters go in as AAD: lowering `m_cost` in the file now
/// invalidates the wrapper instead of making the attack cheaper.
pub(crate) fn wrap_master_key(
    wrapping_key: &[u8; 32],
    master: &[u8; 32],
    vault_id: &str,
    kdf: &KdfParams,
) -> Result<WrappedKey> {
    seal_master_key(wrapping_key, master, &kdf_aad(vault_id, kdf))
}

/// Unwraps the master key. The AEAD failing IS the password check: there is no
/// separate verifier on disk, and so nothing derived from the key leaks in the
/// header that goes up to Drive.
pub(crate) fn unwrap_master_key(
    wrapping_key: &[u8; 32],
    wrapped: &WrappedKey,
    vault_id: &str,
    kdf: &KdfParams,
) -> Result<Zeroizing<[u8; 32]>> {
    open_master_key(wrapping_key, wrapped, &kdf_aad(vault_id, kdf))
        .map_err(|_| anyhow!("Invalid master password"))
}

/// The AEAD of every master key wrapper, whether by password or by Ledger:
/// XChaCha20-Poly1305 with a random nonce. Only the AAD differs between the two.
pub(crate) fn seal_master_key(
    wrapping_key: &[u8; 32],
    master: &[u8; 32],
    aad: &[u8],
) -> Result<WrappedKey> {
    let nonce = random_nonce();
    let cipher = XChaCha20Poly1305::new(wrapping_key.into());
    let msg = master.as_ref();
    let ciphertext = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg, aad })
        .map_err(|_| anyhow!("Failed to wrap the master key"))?;

    Ok(WrappedKey { nonce, ciphertext })
}

pub(crate) fn open_master_key(
    wrapping_key: &[u8; 32],
    wrapped: &WrappedKey,
    aad: &[u8],
) -> Result<Zeroizing<[u8; 32]>> {
    let cipher = XChaCha20Poly1305::new(wrapping_key.into());
    let msg = wrapped.ciphertext.as_ref();
    let plaintext = cipher
        .decrypt(XNonce::from_slice(&wrapped.nonce), Payload { msg, aad })
        .map(Zeroizing::new)
        .map_err(|_| anyhow!("Invalid master key wrapper"))?;

    if plaintext.len() != 32 {
        return Err(anyhow!("Master key has an invalid length"));
    }

    let mut master = Zeroizing::new([0u8; 32]);
    master.copy_from_slice(&plaintext);
    Ok(master)
}

/// AAD of the master key wrapper.
///
/// It includes the `vault_id` so that one vault's header does not unwrap in
/// another: without it, swapping `openptl.bin` between two vaults of the same user was
/// accepted by the AEAD, and the KDF parameters were the only thing bound.
fn kdf_aad(vault_id: &str, kdf: &KdfParams) -> Vec<u8> {
    let mut aad = Vec::with_capacity(96);
    aad.extend_from_slice(b"openptl/v1/kdf|");
    aad.extend_from_slice(vault_id.as_bytes());
    aad.push(b'|');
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

///
/// The previous version derived the nonce from the content itself, which revealed
/// when two files held the same thing and would not survive the mutation
/// log, where distinct batches can have identical content.
pub(crate) fn random_nonce() -> [u8; 24] {
    let mut nonce = [0u8; 24];
    OsRng.fill_bytes(&mut nonce);
    nonce
}

/// Encrypts a vault file. `aad` binds the content to the vault, the kind and the
/// id: without it, swapping one `.bin` for another went unnoticed.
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
        .map_err(|_| anyhow!("Failed to encrypt payload"))?;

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
            "Unsupported file version. Current: {}, found: {}",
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
        .map_err(|_| anyhow!("Failed to decrypt {}", context_message))?;

    decode_bin(&plaintext, &format!("Failed to decode {}", context_message))
}

/// Envelope of the objects that go to Drive: `[nonce 24][ciphertext]`.
///
/// The body is JSON, not bincode: batches and snapshots cross different
/// versions of the application, and a positional format would make a new field
/// invalidate the history already published by the other devices.
///
/// The key here is the `RemoteObject` subkey, never the master: that way the local file
/// decryptor does not accept a remote object, nor the other way around.
pub fn encrypt_remote_blob<T: Serialize>(
    payload: &T,
    key: &[u8; 32],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(payload).context("Failed to serialize remote object")?;
    let plaintext = pad_to_band(&body)?;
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
        .map_err(|_| anyhow!("Failed to encrypt remote object"))?;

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
        return Err(anyhow!("Remote object truncated"));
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
        .map_err(|_| anyhow!("Failed to decrypt remote object"))?;
    serde_json::from_slice(unpad_from_band(&plaintext)?).context("Failed to decode remote object")
}

pub(crate) fn touch_local_change(payload: &mut VaultPayload) {
    payload.sync.last_local_change = Utc::now().timestamp();
}

pub(crate) fn normalize_option(input: Option<String>) -> Option<String> {
    input
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// AAD of the objects published on Drive.
///
/// It separates batch from snapshot by design, not by accident of the JSON format: before,
/// they were only never confused because the structs were different. It also binds the
/// object to the vault, so a batch from another vault does not decrypt.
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

/// Padding band of the remote objects.
///
/// Without it the file size says what it is: "edited a field" is a few
/// bytes and "stored a private key" is a few thousand. Whoever sees the folder does not
/// read the content, but reads the size — and with the file name already opaque, the
/// size becomes the last readable metadata.
const REMOTE_PAD_BAND: usize = 4096;

/// Prefixes the real length and pads up to the next multiple of the band.
fn pad_to_band(body: &[u8]) -> Result<Vec<u8>> {
    let len = u32::try_from(body.len()).map_err(|_| anyhow!("Remote object too large"))?;

    let framed = 4 + body.len();
    let padded = framed.div_ceil(REMOTE_PAD_BAND) * REMOTE_PAD_BAND;

    let mut out = Vec::with_capacity(padded);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(body);
    out.resize(padded, 0);
    Ok(out)
}

/// Undoes `pad_to_band`.
fn unpad_from_band(padded: &[u8]) -> Result<&[u8]> {
    if padded.len() < 4 {
        return Err(anyhow!("Remote object truncated"));
    }
    let len = u32::from_le_bytes([padded[0], padded[1], padded[2], padded[3]]) as usize;
    padded
        .get(4..4 + len)
        .ok_or_else(|| anyhow!("Declared length is larger than the remote object"))
}
