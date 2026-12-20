//! Environment to rehearse AI use with the real application.

use std::path::PathBuf;
use std::time::Duration;

use crate::libs::models::{AgentAccess, AgentMode, AgentServer, ConnectionProfile};
use crate::libs::ssh::test_server::{TestServer, PASSWORD, USER};
use crate::libs::vault::{VaultManager, VaultRegistry};

/// Creates a disposable vault in `OPENPTL_E2E_DIR` and keeps a fake SSH server
/// running until the file `parar` exists. The application and `openptl mcp`, in
/// a development build, use that vault through the same variable.
#[tokio::test]
#[ignore = "support for the rehearsal with the application open"]
async fn agent_e2e_world() {
    let dir = PathBuf::from(std::env::var("OPENPTL_E2E_DIR").expect("OPENPTL_E2E_DIR"));
    let server = TestServer::start().await;
    // `port:user:password` of a real server on this machine.
    let real = std::env::var("OPENPTL_E2E_SSH").ok();
    let mut real = real.iter().flat_map(|text| text.split(':'));
    let port = real
        .next()
        .map_or(server.port, |port| port.parse().expect("port"));
    let user = real.next().unwrap_or(USER);
    let password = real.next().unwrap_or(PASSWORD);
    {
        let mut registry = VaultRegistry::new_in(dir.clone()).expect("registry");
        registry.create("Ensaio").expect("vault");
        let path = registry.selected_path().expect("path");
        let mut vault = VaultManager::open_at(path).expect("open");
        const MASTER: &str = "senha-mestra-longa";
        vault.init(MASTER.into()).expect("init");
        vault.use_release_kdf(MASTER).expect("header");
        // On by default: without this the test vault would go to the real
        // account.
        vault.set_auto_sync(false).expect("no sync");
        let modes = [Some(AgentMode::Ask), Some(AgentMode::Free), None];
        let mut servers = Vec::new();
        for (name, mode) in ["Loja", "Testes", "Producao"].into_iter().zip(modes) {
            let profile = ConnectionProfile {
                name: name.into(),
                host: "127.0.0.1".into(),
                port,
                username: user.into(),
                password: Some(password.into()),
                ..ConnectionProfile::default()
            };
            let connection_id = vault.connection_save(profile).expect("profile").id;
            servers.extend(mode.map(|mode| AgentServer {
                connection_id,
                mode,
            }));
        }
        let access = AgentAccess {
            version: 1,
            enabled: true,
            servers,
        };
        vault.agent_access_save(&access).expect("permissions");
    }
    crate::libs::termius::write_sample(&dir.join("termius"));
    std::fs::write(dir.join("pronto"), "").expect("ready");
    while !dir.join("parar").exists() {
        let seen = server.commands().join("\n");
        std::fs::write(dir.join("comandos"), seen).expect("commands");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
