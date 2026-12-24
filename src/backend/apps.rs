//! Authorized applications, on the facade.
//!
//! One place to ask "may this client do that", so the browser extension and
//! the AI stop answering it each in their own way.

use anyhow::Result;

use super::Backend;
use crate::libs::models::{AgentMode, App, AppServer, AppsPayload, BUILTIN_MCP_KEY};
use crate::libs::vault::VaultManager;
use crate::permissions;

impl Backend {
    pub fn apps(&self) -> Result<AppsPayload> {
        self.vault()?.apps()
    }

    pub fn app_save(&self, app: App) -> Result<App> {
        self.vault()?.app_save(app)
    }

    pub fn app_forget(&self, key: &str) -> Result<()> {
        self.vault()?.app_forget(key)
    }

    /// Whether an application holds a scope.
    ///
    /// Unknown key answers no. A client that was forgotten while connected
    /// must stop being served at the next request, without anyone having to
    /// remember to hang up.
    pub fn app_allows(&self, key: &str, scope: &str) -> bool {
        self.apps()
            .ok()
            .and_then(|payload| payload.find(key).map(|app| app.allows(scope)))
            .unwrap_or(false)
    }

    /// The release of one server to one application, if there is one.
    pub fn app_server(&self, key: &str, connection_id: &str) -> Option<AppServer> {
        self.apps()
            .ok()?
            .find(key)
            .and_then(|app| app.server(connection_id))
            .cloned()
    }

    /// Brings the two older files into the application list, once.
    ///
    /// The vault is locked HERE, for the whole pass, and `adopt_existing`
    /// only ever sees the open vault. It used to lock again to save each
    /// application while the loop still held the first guard, and the
    /// window froze for good on every unlock with a paired extension.
    pub fn apps_adopt_existing(&self) -> Result<usize> {
        let mut vault = self.vault()?;
        adopt_existing(&mut vault)
    }
}

/// Builds the application list out of what the two older files already
/// say, once, so nobody has to pair again after updating.
///
/// Reads and does not write the old files: they stay where they are
/// while the two paths still use them. Running twice changes nothing,
/// because saving replaces by key.
fn adopt_existing(vault: &mut VaultManager) -> Result<usize> {
    let known = vault.apps()?;
    let mut adopted = 0;

    for pairing in vault.browser_pairings().unwrap_or_default() {
        // The key is bytes in the old file and hex here: the window and
        // the log show it, and raw bytes have no readable form.
        let key = hex_of(&pairing.key);
        if known.find(&key).is_some() {
            continue;
        }
        // The extension could do everything once paired, so that is
        // what it keeps: taking permissions away in an update would
        // break it without the person having asked for anything.
        vault.app_save(App {
            key,
            label: pairing.browser.clone(),
            kind: crate::libs::models::KIND_BROWSER.into(),
            scopes: vec![
                permissions::WEBSITES_LIST.into(),
                permissions::WEBSITES_FILL.into(),
                permissions::WEBSITES_WRITE.into(),
                permissions::PASSKEYS_USE.into(),
            ],
            paired_at: pairing.created_at,
            ..App::default()
        })?;
        adopted += 1;
    }

    // The AI's releases, from `agent_access.bin`. Without this the
    // built-in bridge arrives with no grant at all, and everything the
    // person had already released stops being visible to it -- while
    // the Applications screen shows a bridge that may do nothing and
    // says nothing about why.
    if known.find(BUILTIN_MCP_KEY).is_none() {
        let access = vault.agent_access().unwrap_or_default();
        if !access.servers.is_empty() || access.enabled {
            vault.app_save(App {
                key: BUILTIN_MCP_KEY.into(),
                kind: crate::libs::models::KIND_MCP.into(),
                // What the old page could do: see the released
                // servers and run commands on them. Not the files --
                // those verbs did not exist then, so nobody agreed to
                // them, and an update must not widen a grant.
                scopes: vec![
                    permissions::CONNECTIONS_LIST.into(),
                    permissions::SSH_EXEC.into(),
                ],
                servers: access
                    .servers
                    .iter()
                    .map(|server| AppServer {
                        connection_id: server.connection_id.clone(),
                        ask_every_command: server.mode == AgentMode::Ask,
                        ..AppServer::default()
                    })
                    .collect(),
                enabled: access.enabled,
                ..App::default()
            })?;
            adopted += 1;
        }
    }
    Ok(adopted)
}

/// A public key as text, for the window and the log to have something to
/// show. Lowercase hex, never shortened: a shortened key invites comparing
/// the first characters, which is exactly what an attacker would match.
fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Backend {
    /// The published extensions list, or nothing.
    ///
    /// Nothing is a normal answer: it is fetched over the network and
    /// the catalogue works without it. What cannot come from here is a
    /// built-in — those are written in the interface, because OpenPtl
    /// is what provides them.
    pub fn extensions_published(&self) -> Result<Vec<crate::libs::models::ExtensionEntry>> {
        self.runtime.block_on(crate::libs::sync::fetch_extensions())
    }

    /// Makes an enrolment code and the entry it will bind to.
    pub fn enrolment_open(&self, label: &str, kind: &str) -> Result<String> {
        self.vault()?.enrolment_open(label, kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::models::KIND_BROWSER;

    #[test]
    fn a_paired_extension_is_adopted_once() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut vault = VaultManager::open_at(dir.path().join("cofre")).expect("open");
        vault.init("senha-mestra-longa".into()).expect("init");
        vault.browser_pair(&[4; 65], "Firefox").expect("pair");
        vault.browser_pair(&[5; 65], "Chrome").expect("pair");

        assert_eq!(adopt_existing(&mut vault).expect("adopt"), 2);
        let apps = vault.apps().expect("apps");
        let firefox = apps.find(&hex_of(&[4; 65])).expect("adopted");
        assert_eq!(firefox.label, "Firefox");
        assert_eq!(firefox.kind, KIND_BROWSER);
        assert!(firefox.allows(permissions::WEBSITES_FILL));

        assert_eq!(adopt_existing(&mut vault).expect("again"), 0);
        assert_eq!(vault.apps().expect("apps").apps.len(), 2);
    }
}
