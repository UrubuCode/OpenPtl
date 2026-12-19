//! O que já foi descoberto sobre cada servidor, lembrado entre sessões.
//!
//! Fora do cofre, e não dentro: é dado **derivado** — uma conexão nova
//! redescobre em cinco segundos. Pôr no cofre custaria uma entrada no log de
//! mutações, que viaja para os outros aparelhos, para guardar algo que cada
//! aparelho obtém sozinho.
//!
//! Fora de `ConnectionProfile` pela razão de sempre: o formato local é
//! posicional, e um campo a mais invalidaria todo cofre existente.
//!
//! A chave é o id da conexão, que é um UUID. O arquivo em claro diz
//! "o servidor de id tal roda Debian", e não diz qual servidor é esse — sem
//! o cofre, o id não leva a lugar nenhum.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::constants::PLATFORMS_FILE_NAME;

type Known = BTreeMap<String, String>;

fn path() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("com", "urubucode", "openptl")?;
    Some(dirs.config_dir().join(PLATFORMS_FILE_NAME))
}

/// Tudo o que já se sabe. Arquivo ausente ou ilegível vale vazio: é cache.
pub fn load() -> Known {
    let Some(path) = path() else {
        return Known::new();
    };

    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// O que se sabe de uma conexão.
pub fn get(connection_id: &str) -> String {
    load().get(connection_id).cloned().unwrap_or_default()
}

/// Guarda o que foi descoberto.
///
/// Id vazio ou plataforma vazia não gravam: "não descobri" não é um fato que
/// valha ocupar disco, e gravá-lo impediria uma tentativa futura de corrigir.
pub fn remember(connection_id: &str, platform_id: &str) {
    if connection_id.is_empty() || platform_id.is_empty() {
        return;
    }

    let mut known = load();
    if known.get(connection_id).map(String::as_str) == Some(platform_id) {
        return;
    }

    known.insert(connection_id.to_string(), platform_id.to_string());
    let _ = write(&known);
}

/// Esquece uma conexão apagada, para o arquivo não crescer para sempre.
pub fn forget(connection_id: &str) {
    let mut known = load();
    if known.remove(connection_id).is_some() {
        let _ = write(&known);
    }
}

fn write(known: &Known) -> anyhow::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec_pretty(known)?)?;
    Ok(())
}
