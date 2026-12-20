//! Update check and download, exposed to the interface.
//!
//! The download hands over a verified installer; opening that installer is a
//! separate, explicit action by the user. Nothing installs itself.

use anyhow::{Context, Result};

use super::Backend;
use crate::libs::updater::{read_channel, write_channel, Availability, Channel, Updater};

/// Version of the running binary, recorded at build time.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

impl Backend {
    /// Queries the channel manifest and returns the result through the callback.
    pub fn update_check<F>(&self, channel: Channel, on_result: F)
    where
        F: FnOnce(Result<Availability>) + Send + 'static,
    {
        self.runtime.spawn(async move {
            let outcome = match Updater::new(CURRENT_VERSION) {
                Ok(updater) => updater.check(channel).await,
                Err(error) => Err(error),
            };
            on_result(outcome);
        });
    }

    /// Downloads the installer and verifies the signature before writing to disk.
    pub fn update_download<F>(&self, channel: Channel, on_result: F)
    where
        F: FnOnce(Result<std::path::PathBuf>) + Send + 'static,
    {
        let destination = self.update_directory();

        self.runtime.spawn(async move {
            let outcome = match (Updater::new(CURRENT_VERSION), destination) {
                (Ok(updater), Ok(directory)) => updater.download(channel, &directory).await,
                (Err(error), _) | (_, Err(error)) => Err(error),
            };
            on_result(outcome);
        });
    }

    /// Hands the installer to the system. The user finishes the installation
    /// there; a running binary cannot safely replace itself.
    pub fn update_open(&self, installer: &std::path::Path) -> Result<()> {
        open::that_detached(installer)
            .with_context(|| format!("Failed to open {}", installer.display()))
    }

    /// Where downloaded installers live: next to the vault, not in a
    /// temporary folder the system could clean in the middle of the download.
    fn update_directory(&self) -> Result<std::path::PathBuf> {
        Ok(self.vault()?.storage_path().join("updates"))
    }

    /// Chosen channel, read from the file next to the vault.
    pub fn update_channel(&self) -> Channel {
        self.vault()
            .map(|vault| read_channel(&vault.storage_path()))
            .unwrap_or_default()
    }

    pub fn set_update_channel(&self, channel: Channel) -> Result<()> {
        let directory = self.vault()?.storage_path();
        write_channel(&directory, channel)
    }
}
