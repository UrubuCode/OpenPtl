//! Vault utilities that are not cryptography.

use super::*;

/// Android/iOS have no such file, so this is desktop-only.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) fn legacy_known_hosts_content() -> Option<String> {
    // A test never reads the ~/.ssh of whoever runs the suite: the result would depend on the
    // machine and the real hosts would leak into the test output.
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
        return Err(anyhow!("Invalid {} ID: {}", kind, value));
    }
    Ok(())
}
