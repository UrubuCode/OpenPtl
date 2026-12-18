use super::*;
use crate::libs::known_hosts::{parse_trusted_hosts, render_trusted_hosts};

impl VaultManager {
    /// Working known_hosts file materialized from the vault. Lives under the app
    /// data dir (no HOME dependency), so it works on Android. russh verifies host
    /// keys against this file; its content is mirrored into the encrypted vault.
    pub fn known_hosts_path(&self) -> PathBuf {
        self.known_hosts_path.clone()
    }

    pub(super) fn write_known_hosts_file(&self, content: &str) -> Result<()> {
        if let Some(parent) = self.known_hosts_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        write_atomic(&self.known_hosts_path, content.as_bytes()).with_context(|| {
            format!(
                "Falha ao escrever known_hosts em {}",
                self.known_hosts_path.display()
            )
        })
    }

    pub(super) fn read_known_hosts_store(&self) -> Result<String> {
        if !self.known_hosts_bin_path.exists() {
            return Ok(String::new());
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&self.known_hosts_bin_path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(KNOWN_HOSTS_FILE_NAME, ""),
            KNOWN_HOSTS_FILE_NAME,
        )
    }

    pub(super) fn write_known_hosts_store(&self, content: &str) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            &content.to_string(),
            &key,
            &self.aad_for(KNOWN_HOSTS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.known_hosts_bin_path, &encrypted)
    }
    /// Materializa o arquivo de trabalho a partir do cofre.
    ///
    /// A leitura NAO usa `unwrap_or_default`: uma falha de decifragem virava
    /// conteudo vazio, e o `~/.ssh/known_hosts` do sistema era entao importado
    /// por cima, apagando em silencio os hosts confirmados no cofre.
    pub(super) fn apply_known_hosts_after_load(&mut self) -> Result<()> {
        let content = self.read_known_hosts_store()?;
        self.write_known_hosts_file(&content)
    }

    /// Importa UMA vez o `~/.ssh/known_hosts` do sistema, na criação do cofre.
    ///
    /// Antes isso acontecia em todo desbloqueio sempre que o cofre estava
    /// vazio: revogar o último host trazia o arquivo do sistema inteiro de
    /// volta na abertura seguinte. As linhas entram como confiáveis porque não
    /// há como saber quais o usuário confirmou — é o preço de não perder o que
    /// ele já tinha.
    pub(super) fn import_system_known_hosts(&mut self) -> Result<()> {
        if !self.read_known_hosts_store()?.trim().is_empty() {
            return Ok(());
        }
        let Some(legacy) = legacy_known_hosts_content() else {
            return Ok(());
        };
        self.write_known_hosts_store(&legacy)?;
        self.write_known_hosts_file(&legacy)
    }
    ///
    /// Nunca infere remoção da ausência de uma linha. Duas razões: a leitura do
    /// arquivo usava `unwrap_or_default`, então uma falha virava conteúdo vazio
    /// e, com um registro por host, isso seria revogação em massa permanente; e
    /// o arquivo de trabalho não é a fonte da verdade, o cofre é.
    ///
    /// Revogar é operação explícita: `revoke_known_host`.
    pub fn capture_known_hosts(&mut self) -> Result<()> {
        self.assert_unlocked()?;

        let Ok(content) = fs::read_to_string(&self.known_hosts_path) else {
            // Não conseguir ler não é motivo para mexer no cofre.
            return Ok(());
        };

        let known: std::collections::BTreeSet<String> =
            parse_trusted_hosts(&self.read_known_hosts_store()?)
                .iter()
                .map(|host| host.record_id())
                .collect();

        let mut merged = self.read_known_hosts_store()?;
        let mut added = false;
        for host in parse_trusted_hosts(&content) {
            if known.contains(&host.record_id()) {
                continue;
            }
            merged.push_str(&host.to_line());
            merged.push('\n');
            added = true;
        }

        if !added {
            return Ok(());
        }
        self.write_known_hosts_store(&merged)?;
        self.capture_mutations()
    }

    /// Revoga um host: lápide no registro, e o arquivo de trabalho é regenerado
    /// sem ele.
    ///
    /// Lápide e não um campo `revoked` porque um booleano reabriria LWW sobre a
    /// revogação, e todo consumidor teria de lembrar de filtrar.
    pub fn revoke_known_host(&mut self, line_raw: &str) -> Result<()> {
        self.assert_unlocked()?;

        let doomed: std::collections::BTreeSet<String> = parse_trusted_hosts(line_raw)
            .iter()
            .map(|host| host.record_id())
            .collect();
        if doomed.is_empty() {
            return Err(anyhow!("Linha de known_hosts invalida"));
        }

        let kept: Vec<_> = parse_trusted_hosts(&self.read_known_hosts_store()?)
            .into_iter()
            .filter(|host| !doomed.contains(&host.record_id()))
            .collect();

        let content = render_trusted_hosts(&kept);
        self.write_known_hosts_store(&content)?;
        self.write_known_hosts_file(&content)?;
        self.capture_mutations()
    }

    /// Hosts confiaveis do cofre, ja decifrados.
    ///
    /// E isto que a verificacao de chave de host consome: a decisao sai daqui,
    /// nao de um arquivo em disco que outro processo do mesmo usuario pode
    /// editar durante a sessao.
    pub fn trusted_hosts(&self) -> Result<Vec<crate::libs::known_hosts::TrustedHost>> {
        self.assert_unlocked()?;
        Ok(crate::libs::known_hosts::parse_trusted_hosts(
            &self.read_known_hosts_store()?,
        ))
    }

    /// Grava um host que o usuario acabou de confirmar.
    ///
    /// Aditivo: nunca remove o que ja estava la. Remover e `revoke_known_host`.
    pub fn trust_host(&mut self, host: &crate::libs::known_hosts::TrustedHost) -> Result<()> {
        self.assert_unlocked()?;

        let mut hosts = self.trusted_hosts()?;
        if hosts
            .iter()
            .any(|known| known.record_id() == host.record_id())
        {
            return Ok(());
        }
        hosts.push(host.clone());

        let content = crate::libs::known_hosts::render_trusted_hosts(&hosts);
        self.write_known_hosts_store(&content)?;
        self.write_known_hosts_file(&content)?;
        self.capture_mutations()
    }

    /// Apaga o arquivo de trabalho em claro.
    ///
    /// Ele é o inventário completo de servidores — nomes, portas e chaves de
    /// host — e ficava no disco depois de trancar o cofre, à disposição de quem
    /// lesse o disco ou um backup. Chamado no `lock`.
    pub(super) fn discard_working_known_hosts(&self) -> Result<()> {
        match fs::remove_file(&self.known_hosts_path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| {
                format!(
                    "Falha ao remover known_hosts de trabalho {}",
                    self.known_hosts_path.display()
                )
            }),
        }
    }
}
