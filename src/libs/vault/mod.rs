// Troca de senha mestre, reset do cofre e gestão de servidores de auth ainda
// não têm tela.
#![allow(dead_code)]

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, Context, Result};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use chrono::Utc;
use hkdf::Hkdf;
use rand::{rngs::OsRng, RngCore};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::constants::{
    CURRENT_PAYLOAD_VERSION, CURRENT_STORAGE_VERSION, KNOWN_HOSTS_FILE_NAME, MANIFEST_FILE_NAME,
    MUTATIONS_FILE_NAME, NOTES_FILE_NAME, OPENPTL_FILE_NAME, PROFILE_FILE_NAME,
    STORAGE_FILE_EXTENSION,
};
use crate::libs::cancel::{CancelOnDrop, CancelToken};
use crate::libs::models::{
    AppSettings, AuthServer, ConnectionProfile, KeychainEntry, ManifestBinPayload, Note,
    NotesBinPayload, ProfileBinPayload, SecretString, SyncMetadata, VaultPayload, VaultStatus,
    WindowState,
};

mod additions;
mod agent_access;
mod apps;
mod auto_sync;
mod browser_pairings;
mod crypto;
mod files;
mod groups;
mod helpers;
mod known_hosts;
mod ledger;
mod lifecycle;
mod mutations;
mod notes;
mod passkeys;
mod persistence;
mod records;
mod registry;
mod session;
mod site_archive;
mod site_logins;
mod storage;
mod sync_target;

pub use additions::Additions;
pub use browser_pairings::BrowserPairing;
pub(crate) use crypto::*;
pub use crypto::{remote_aad, KdfParams, RemoteObjectKind};
pub(crate) use helpers::*;
pub use site_archive::{OldPassword, TrashedLogin};
pub use site_logins::{normalize_site, replace_sites, sites_are_exact};
pub(crate) use storage::*;

/// Identidade da sessão aberta, com o token que a derruba.
///
/// O `Drop` cancela: trancar, trocar de cofre ou encerrar o aplicativo
/// interrompe a rodada sem depender de alguém lembrar de cancelar.
#[derive(Debug)]
struct SessionGuard {
    id: uuid::Uuid,
    cancel: CancelOnDrop,
}

impl SessionGuard {
    fn new() -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            cancel: CancelOnDrop::new(CancelToken::new()),
        }
    }

    fn token(&self) -> CancelToken {
        self.cancel.token()
    }
}
pub use ledger::LedgerInfo;
pub use lifecycle::MIN_MASTER_PASSWORD;
pub use session::SyncSession;

pub use registry::VaultRegistry;

// Sem `Clone`: a sessão é única por cofre aberto, e clonar o runtime
// duplicaria a prova de posse.
#[derive(Debug, Default)]
struct VaultRuntime {
    unlocked: bool,
    /// Chave mestra em claro só enquanto o cofre está aberto.
    master: Option<Zeroizing<[u8; 32]>>,
    kdf: Option<KdfParams>,
    payload: Option<VaultPayload>,
    created_at: Option<i64>,
    /// Trava a captura enquanto o cofre está sendo reescrito a partir do log:
    /// sem ela, materializar geraria mutações descrevendo o que acabou de
    /// chegar de outro aparelho.
    materializing: bool,
    /// Prova de que este cofre está destrancado. Trocar de cofre ou trancar
    /// derruba a sessão, e com ela qualquer rodada de sincronia em voo.
    session: Option<SessionGuard>,
    /// Dispara só ao trancar. `session` não serve para isso: cancelar uma
    /// rodada de sincronia também a troca.
    open: Option<CancelOnDrop>,
}

pub struct VaultManager {
    storage_root: PathBuf,
    openptl_path: PathBuf,
    profile_path: PathBuf,
    manifest_path: PathBuf,
    known_hosts_path: PathBuf,
    known_hosts_bin_path: PathBuf,
    notes_path: PathBuf,
    mutations_path: PathBuf,
    runtime: VaultRuntime,
}

/// A chave mestra embrulhada pela chave derivada da senha.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrappedKey {
    pub nonce: [u8; 24],
    pub ciphertext: Vec<u8>,
}

/// Cabeçalho do cofre, em `openptl.bin`. Não é cifrado, mas o AEAD do embrulho
/// autentica os parâmetros do KDF, então adulterá-los invalida o embrulho em
/// vez de baratear um ataque.
///
/// Não há verificador de chave: desembrulhar é a verificação.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct OpenPtlBin {
    version: u32,
    kdf: KdfParams,
    wrapped_key: WrappedKey,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct EncryptedBin {
    version: u32,
    nonce: [u8; 24],
    ciphertext: Vec<u8>,
    updated_at: i64,
}

impl VaultManager {
    /// Abre o cofre que vive num diretório. Quem escolhe o diretório é o
    /// `VaultRegistry`: o gerenciador não sabe que existem outros cofres, o
    /// que mantém cada um isolado do resto.
    pub fn open_at(storage_root: std::path::PathBuf) -> Result<Self> {
        fs::create_dir_all(&storage_root)
            .with_context(|| format!("Falha ao criar diretorio {}", storage_root.display()))?;

        Ok(Self {
            openptl_path: storage_root.join(OPENPTL_FILE_NAME),
            profile_path: storage_root.join(PROFILE_FILE_NAME),
            manifest_path: storage_root.join(MANIFEST_FILE_NAME),
            known_hosts_path: storage_root.join("known_hosts"),
            known_hosts_bin_path: storage_root.join(KNOWN_HOSTS_FILE_NAME),
            notes_path: storage_root.join(NOTES_FILE_NAME),
            mutations_path: storage_root.join(MUTATIONS_FILE_NAME),
            storage_root,
            runtime: VaultRuntime::default(),
        })
    }

    /// Pasta onde os arquivos criptografados do cofre vivem.
    pub fn storage_path(&self) -> PathBuf {
        self.storage_root.clone()
    }

    pub fn status(&self) -> Result<VaultStatus> {
        let initialized = self.vault_initialized();
        let recoverable = self.openptl_exists() && !initialized;

        Ok(VaultStatus {
            initialized,
            locked: !self.runtime.unlocked,
            recoverable,
        })
    }
}

#[cfg(test)]
mod crypto_tests;
#[cfg(test)]
mod isolation_tests;
#[cfg(test)]
mod ledger_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod site_logins_tests;
#[cfg(test)]
mod sync_target_tests;
#[cfg(test)]
mod tests;
