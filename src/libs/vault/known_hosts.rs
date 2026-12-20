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
                "Failed to write known_hosts at {}",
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
    /// Materializes the working file from the vault.
    ///
    /// The read does NOT use `unwrap_or_default`: a decryption failure became
    /// empty content, and the system `~/.ssh/known_hosts` was then imported
    /// on top, silently erasing the hosts confirmed in the vault.
    pub(super) fn apply_known_hosts_after_load(&mut self) -> Result<()> {
        let content = self.read_known_hosts_store()?;
        self.write_known_hosts_file(&content)
    }

    /// Imports the system `~/.ssh/known_hosts` ONCE, when the vault is created.
    ///
    /// Before, this happened on every unlock whenever the vault was
    /// empty: revoking the last host brought the whole system file back on the
    /// next open. The lines come in as trusted because there is no
    /// way to know which ones the user confirmed — it is the price of not losing what
    /// they already had.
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
    /// Never infers removal from the absence of a line. Two reasons: reading the
    /// file used `unwrap_or_default`, so a failure became empty content
    /// and, with one record per host, that would be permanent mass revocation; and
    /// the working file is not the source of truth, the vault is.
    ///
    /// Revoking is an explicit operation: `revoke_known_host`.
    pub fn capture_known_hosts(&mut self) -> Result<()> {
        self.assert_unlocked()?;

        let Ok(content) = fs::read_to_string(&self.known_hosts_path) else {
            // Not being able to read is no reason to touch the vault.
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

    /// Revokes a host: tombstone on the record, and the working file is regenerated
    /// without it.
    ///
    /// A tombstone and not a `revoked` field because a boolean would reopen LWW over the
    /// revocation, and every consumer would have to remember to filter.
    pub fn revoke_known_host(&mut self, line_raw: &str) -> Result<()> {
        self.assert_unlocked()?;

        let doomed: std::collections::BTreeSet<String> = parse_trusted_hosts(line_raw)
            .iter()
            .map(|host| host.record_id())
            .collect();
        if doomed.is_empty() {
            return Err(anyhow!("Invalid known_hosts line"));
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

    /// Trusted hosts of the vault, already decrypted.
    ///
    /// This is what the host key verification consumes: the decision comes from here,
    /// not from a file on disk that another process of the same user can
    /// edit during the session.
    pub fn trusted_hosts(&self) -> Result<Vec<crate::libs::known_hosts::TrustedHost>> {
        self.assert_unlocked()?;
        Ok(crate::libs::known_hosts::parse_trusted_hosts(
            &self.read_known_hosts_store()?,
        ))
    }

    /// Stores a host the user has just confirmed.
    ///
    /// Additive: never removes what was already there. Removing is `revoke_known_host`.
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

    /// Deletes the working file in the clear.
    ///
    /// It is the complete inventory of servers — names, ports and host
    /// keys — and it stayed on disk after locking the vault, within reach of whoever
    /// read the disk or a backup. Called in `lock`.
    pub(super) fn discard_working_known_hosts(&self) -> Result<()> {
        match fs::remove_file(&self.known_hosts_path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| {
                format!(
                    "Failed to remove working known_hosts {}",
                    self.known_hosts_path.display()
                )
            }),
        }
    }
}
