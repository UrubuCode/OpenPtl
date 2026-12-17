//! Segundo embrulho da chave mestra, aberto pela assinatura de um Ledger.
//!
//! O app Ethereum do Ledger assina uma mensagem fixa num caminho reservado; a
//! assinatura é determinística, passa por HKDF e vira a chave que embrulha a
//! MESMA chave mestra que a senha embrulha em `openptl.bin`. Fica em
//! `ledger.bin`, arquivo próprio, para não tocar o cabeçalho posicional.
//!
//! A senha continua sempre valendo. O Ledger é um atalho: `ledger.bin` nunca
//! existe sem `openptl.bin`, trocar a senha não mexe nele, e apagá-lo só tira
//! o atalho.
//!
//! LIMITAÇÃO CONHECIDA (a mesma da auditoria do cofre `chaves`): a assinatura
//! de uma mensagem fixa é um segredo ESTÁTICO. O aparelho não faz
//! desafio-resposta de verdade — quem capturar esses 64 bytes uma vez (memória
//! do processo, um site que convença o dono a assinar o mesmo texto) abre o
//! cofre para sempre, sem o Ledger, enquanto tiver o `ledger.bin`. Mitigação:
//! a mensagem traz o id do cofre e um sal aleatório guardado no `ledger.bin`,
//! então a assinatura de um cofre não serve para outro nem para o `chaves`, e
//! desativar e reativar sorteia um sal novo, o que aposenta a assinatura
//! antiga. O `ledger.bin` também nunca sobe para o Drive.

use super::*;
use crate::constants::LEDGER_FILE_NAME;

/// Caminho reservado ao cofre, o mesmo do `chaves`. Não guarde fundos nele.
pub const LEDGER_DERIVATION_PATH: &str = "44'/60'/7777'/0/0";

const LEDGER_BIN_VERSION: u32 = 1;
const LEDGER_SALT_LEN: usize = 16;

/// Conteúdo de `ledger.bin`. Não é cifrado, mas todo campo entra no AAD ou na
/// derivação da chave: adulterar qualquer um invalida o embrulho.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct LedgerBin {
    pub(super) version: u32,
    /// Caminho de derivação usado na assinatura.
    pub(super) path: String,
    /// Endereço Ethereum desse caminho, para o dono reconhecer a carteira.
    pub(super) address: String,
    /// Sal aleatório: entra na mensagem assinada e no HKDF.
    pub(super) salt: [u8; LEDGER_SALT_LEN],
    pub(super) wrapped_key: WrappedKey,
    pub(super) created_at: i64,
}

/// O que o Ledger precisa assinar para um cofre.
///
/// Existe como valor separado porque a assinatura acontece FORA do cofre: o
/// aparelho leva até dois minutos esperando o dono, e segurar o cofre durante
/// isso travaria o resto do aplicativo.
#[derive(Debug, Clone)]
pub struct LedgerChallenge {
    pub path: String,
    pub message: String,
    vault_id: String,
    salt: [u8; LEDGER_SALT_LEN],
    /// Sessão em que a senha foi conferida; só existe ao ativar.
    session: Option<uuid::Uuid>,
}

/// Resumo de `ledger.bin` para a interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerInfo {
    pub path: String,
    pub address: String,
}

impl VaultManager {
    fn ledger_path(&self) -> PathBuf {
        self.storage_root.join(LEDGER_FILE_NAME)
    }

    /// O cofre tem um embrulho de Ledger?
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

    /// Primeiro passo da ativação: confere a senha e sorteia o desafio.
    ///
    /// A senha é exigida mesmo com o cofre aberto: ativar cria um segundo
    /// jeito de abrir, e isso não pode ser feito por quem só achou o
    /// aplicativo destrancado.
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

    /// Segundo passo: embrulha a chave mestra com a assinatura e grava
    /// `ledger.bin`. Recusa se o cofre foi trancado ou trocado desde o desafio.
    pub fn ledger_enable(
        &mut self,
        challenge: &LedgerChallenge,
        address: &str,
        signature: &[u8; 64],
    ) -> Result<LedgerInfo> {
        self.assert_unlocked()?;
        if challenge.vault_id != self.vault_id() || challenge.session != Some(self.session_id()?) {
            return Err(anyhow!(
                "O cofre mudou durante a ativação do Ledger. Tente de novo."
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

    /// O que pedir ao Ledger para abrir este cofre. Funciona trancado.
    pub fn ledger_challenge(&self) -> Result<LedgerChallenge> {
        if !self.ledger_enabled() {
            return Err(anyhow!("Este cofre não tem Ledger configurado"));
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

    /// Abre o cofre com a assinatura do Ledger.
    ///
    /// Como na senha, o AEAD falhando É a verificação: assinatura de outra
    /// carteira, de outro cofre ou um `ledger.bin` adulterado caem no mesmo
    /// erro, sem dizer qual foi.
    pub fn unlock_with_ledger(
        &mut self,
        challenge: &LedgerChallenge,
        signature: &[u8; 64],
    ) -> Result<VaultStatus> {
        if self.runtime.unlocked {
            return Err(anyhow!("O cofre já está aberto"));
        }
        if !self.ledger_enabled() {
            return Err(anyhow!("Este cofre não tem Ledger configurado"));
        }
        let header = self.read_supported_header()?;
        let file = self.read_ledger_file()?;
        let vault_id = self.vault_id();
        if challenge.vault_id != vault_id || challenge.salt != file.salt {
            return Err(anyhow!(
                "O cofre mudou enquanto o Ledger assinava. Tente de novo."
            ));
        }

        let key = ledger_wrapping_key(signature, &vault_id, &file);
        let master = open_master_key(&key, &file.wrapped_key, &ledger_aad(&vault_id, &file))
            .map_err(|_| anyhow!("A assinatura deste Ledger não abre o cofre"))?;
        self.open_with_master(master, &header)
    }

    /// Tira o atalho do Ledger. A senha segue abrindo o cofre.
    pub fn ledger_disable(&mut self) -> Result<()> {
        self.assert_unlocked()?;
        let path = self.ledger_path();
        if path.exists() {
            fs::remove_file(&path)
                .with_context(|| format!("Falha ao remover arquivo {}", path.display()))?;
        }
        Ok(())
    }

    fn read_ledger_file(&self) -> Result<LedgerBin> {
        let file: LedgerBin = read_bin_file(&self.ledger_path())?;
        if file.version != LEDGER_BIN_VERSION {
            return Err(anyhow!(
                "Versao de ledger.bin nao suportada. Atual: {}, encontrada: {}",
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
            .ok_or_else(|| anyhow!("Vault bloqueado. Desbloqueie para continuar."))
    }
}

/// Texto que aparece na tela do Ledger. Só ASCII, que é o que o aparelho
/// mostra sem pedir "blind signing".
fn ledger_message(vault_id: &str, salt: &[u8; LEDGER_SALT_LEN]) -> String {
    format!(
        "OpenPtl: abrir o cofre {} (v1, sal {}). Assinar isto NAO move fundos.",
        vault_id,
        to_hex(salt)
    )
}

/// Chave que embrulha a chave mestra, derivada da assinatura por HKDF-SHA256.
///
/// O rótulo separa de qualquer outro uso da mesma assinatura — inclusive do
/// `chaves`, que usa `chaves-ledger-v1` — e amarra a chave ao cofre e ao
/// caminho.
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
        .expect("HKDF de 32 bytes nunca excede o limite de saida");
    key
}

/// AAD do embrulho: tudo o que `ledger.bin` guarda em claro, mais o cofre.
///
/// É o papel que os parâmetros do KDF fazem no embrulho da senha. Não pode
/// ser literalmente o mesmo AAD: aquele contém o sal do Argon2, que muda a
/// cada troca de senha, e a troca de senha não pode quebrar o Ledger.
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
