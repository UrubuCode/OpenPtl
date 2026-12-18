//! Utilitários do cofre que não são criptografia.

use super::*;

/// Android/iOS have no such file, so this is desktop-only.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) fn legacy_known_hosts_content() -> Option<String> {
    // Teste nunca lê o ~/.ssh de quem roda a suíte: o resultado dependeria da
    // máquina e os hosts reais vazariam para a saída do teste.
    if cfg!(test) {
        return None;
    }
    let base = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    let path = PathBuf::from(base).join(".ssh").join("known_hosts");
    fs::read_to_string(path)
        .ok()
        .filter(|content| !content.trim().is_empty())
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) fn legacy_known_hosts_content() -> Option<String> {
    None
}

pub(crate) fn ensure_default_server(servers: &mut Vec<AuthServer>) {
    if !servers.iter().any(|item| item.id == "default") {
        servers.push(AuthServer::default_server());
    }
}

pub(crate) fn ensure_uuid(value: &str, kind: &str) -> Result<()> {
    if uuid::Uuid::parse_str(value).is_err() {
        return Err(anyhow!("ID de {} invalido: {}", kind, value));
    }
    Ok(())
}
