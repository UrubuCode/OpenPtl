//! Ambiente para ensaiar o uso por IA com o aplicativo de verdade.

use std::path::PathBuf;
use std::time::Duration;

use crate::libs::models::{AgentAccess, AgentMode, AgentServer, ConnectionProfile};
use crate::libs::ssh::test_server::{TestServer, PASSWORD, USER};
use crate::libs::vault::{VaultManager, VaultRegistry};

/// Cria um cofre descartável em `OPENPTL_E2E_DIR` e mantém um servidor SSH de
/// mentira até existir o arquivo `parar`. O aplicativo e `openptl mcp`, em
/// compilação de desenvolvimento, usam esse cofre com a mesma variável.
#[tokio::test]
#[ignore = "apoio ao ensaio com o aplicativo aberto"]
async fn agent_e2e_world() {
    let dir = PathBuf::from(std::env::var("OPENPTL_E2E_DIR").expect("OPENPTL_E2E_DIR"));
    let server = TestServer::start().await;
    // `porta:usuario:senha` de um servidor de verdade nesta máquina.
    let real = std::env::var("OPENPTL_E2E_SSH").ok();
    let mut real = real.iter().flat_map(|text| text.split(':'));
    let port = real
        .next()
        .map_or(server.port, |port| port.parse().expect("porta"));
    let user = real.next().unwrap_or(USER);
    let password = real.next().unwrap_or(PASSWORD);
    {
        let mut registry = VaultRegistry::new_in(dir.clone()).expect("registro");
        registry.create("Ensaio").expect("cofre");
        let path = registry.selected_path().expect("caminho");
        let mut vault = VaultManager::open_at(path).expect("abrir");
        const MASTER: &str = "senha-mestra-longa";
        vault.init(MASTER.into()).expect("init");
        vault.use_release_kdf(MASTER).expect("cabeçalho");
        // Ligada por padrão: sem isto o cofre de teste iria para a conta real.
        vault.set_auto_sync(false).expect("sem sincronizar");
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
            let connection_id = vault.connection_save(profile).expect("perfil").id;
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
        vault.agent_access_save(&access).expect("permissões");
    }
    crate::libs::termius::write_sample(&dir.join("termius"));
    std::fs::write(dir.join("pronto"), "").expect("pronto");
    while !dir.join("parar").exists() {
        let seen = server.commands().join("\n");
        std::fs::write(dir.join("comandos"), seen).expect("comandos");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
