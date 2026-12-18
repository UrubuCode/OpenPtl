//! Traz os dados que o Termius guarda neste computador.
//!
//! O Termius não exporta. Os registros ficam num IndexedDB, com os campos
//! sensíveis cifrados por uma chave que ele põe no cofre de credenciais do
//! sistema. Aqui só se lê: nada do Termius é alterado, e nada do que se abre vai
//! para disco ou para o diário.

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

/// Versão do envelope de cifra que conhecemos.
const SEALED: u8 = 4;
/// Cabeçalho, nonce e autenticação: menor que isto não é campo cifrado.
const MIN_SEALED: usize = 2 + 24 + 16;

/// A pasta dos dados, se há Termius neste computador.
pub fn folder() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(rehearsal) = rehearsal() {
        return Some(rehearsal).filter(|data| data.join("CURRENT").is_file());
    }
    let root = directories::BaseDirs::new()?.config_dir().join("Termius");
    let data = root.join("IndexedDB/file__0.indexeddb.leveldb");
    data.join("CURRENT").is_file().then_some(data)
}

/// Num ensaio com cofre descartável, dados falsos: nem a pasta nem a chave do
/// Termius de verdade são tocadas.
#[cfg(debug_assertions)]
fn rehearsal() -> Option<PathBuf> {
    let dir = std::env::var_os("OPENPTL_E2E_DIR")?;
    Some(PathBuf::from(dir).join("termius"))
}

/// Lê tudo. Demora um instante e toca o cofre de credenciais do sistema.
pub fn read(folder: &Path) -> Result<Found> {
    ensure_closed(folder)?;
    let key = Key::from_system()?;
    read_with(folder, &key)
}

fn read_with(folder: &Path, key: &Key) -> Result<Found> {
    convert::convert(&Databases::open(folder)?, key)
}

/// Aberto, o Termius pode estar no meio de uma escrita. O LevelDB segura este
/// arquivo enquanto está em uso, e no Windows isso impede até a leitura.
fn ensure_closed(folder: &Path) -> Result<()> {
    let lock = folder.join("LOCK");
    if lock.exists() && std::fs::File::open(&lock).is_err() {
        return Err(anyhow!("Feche o Termius antes de importar."));
    }
    Ok(())
}

struct Key(XSalsa20Poly1305);

impl Key {
    fn new(encoded: &str) -> Result<Self> {
        let bytes = Zeroizing::new(STANDARD.decode(encoded.trim())?);
        let cipher = XSalsa20Poly1305::new_from_slice(&bytes);
        Ok(Self(cipher.map_err(|_| anyhow!("tamanho"))?))
    }

    fn from_system() -> Result<Self> {
        #[cfg(debug_assertions)]
        if let Some(rehearsal) = rehearsal() {
            return Self::new(&std::fs::read_to_string(rehearsal.join("chave"))?);
        }
        let stored = system_secret().context(
            "Não encontrei a chave do Termius neste computador. Abra o Termius uma vez e feche-o.",
        )?;
        Self::new(&stored).map_err(|_| anyhow!("A chave do Termius está num formato desconhecido."))
    }

    /// O texto de um campo. Campo que não está cifrado volta como está.
    fn open(&self, value: &Value) -> Result<Zeroizing<String>> {
        let text = value.as_str().unwrap_or_default();
        let sealed = STANDARD.decode(text).unwrap_or_default();
        if sealed.first() != Some(&SEALED) || sealed.len() < MIN_SEALED {
            return Ok(Zeroizing::new(text.to_string()));
        }
        let nonce = crypto_secretbox::Nonce::from_slice(&sealed[2..26]);
        let plain = self.0.decrypt(nonce, &sealed[26..]);
        let plain = plain.map_err(|_| anyhow!("Um campo do Termius não abriu"))?;
        Ok(Zeroizing::new(String::from_utf8(plain)?))
    }
}

/// O `keytar`, que o Termius usa, grava bytes UTF-8; o `keyring` os lê como
/// UTF-16. Desfazer a leitura devolve os bytes exatos: a chave é base64, e dois
/// caracteres ASCII juntos sempre formam uma unidade UTF-16 válida.
#[cfg(windows)]
fn system_secret() -> Result<Zeroizing<String>> {
    let entry = keyring::Entry::new_with_target("Termius/localKey", "Termius", "localKey")?;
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
        "Importar do Termius ainda não funciona neste sistema"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ensaio com os dados reais desta máquina. Só imprime contagens.
    #[test]
    #[ignore = "lê o Termius instalado"]
    fn the_real_data_of_this_machine_is_readable() {
        let found = read(&folder().expect("Termius")).expect("ler");
        let with = |test: fn(&FoundHost) -> bool| found.hosts.iter().filter(|h| test(h)).count();
        println!(
            "servidores {} | com senha {} | com chave {} | sem credencial {} | sem usuario {} | porta diferente de 22: {}",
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
            "dentro de grupo {} | grupos diferentes {} | niveis {}",
            with(|h| !h.group.is_empty()),
            folders.iter().filter(|path| !path.is_empty()).count(),
            folders.iter().map(|path| path.len()).max().unwrap_or(0),
        );
        println!(
            "chaves {} (com frase {}) | confiaveis {} | ilegiveis {} | senha deixada de lado {}",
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
            println!("chave privada abre: {}", opened.is_ok());
        }
    }
}
