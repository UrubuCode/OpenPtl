//! Checking for and downloading updates.
//!
//! The Tauri plugin used to do this with minisign signatures. The public key is the
//! same as before, so every artifact already published stays valid and the
//! signing process in the pipeline does not change. What this module will not do under
//! any circumstances is install a binary without checking the signature: without it, an
//! update becomes a path to remote code execution.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

use crate::constants::{
    RELEASE_MANIFEST_CANARY_URL, RELEASE_MANIFEST_STABLE_URL, RELEASE_PUBLIC_KEY,
    RELEASE_USER_AGENT,
};

/// Update channel chosen by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Channel {
    #[default]
    Stable,
    Canary,
}

impl Channel {
    pub fn manifest_url(self) -> &'static str {
        match self {
            Channel::Stable => RELEASE_MANIFEST_STABLE_URL,
            Channel::Canary => RELEASE_MANIFEST_CANARY_URL,
        }
    }

    pub fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "canary" => Channel::Canary,
            _ => Channel::Stable,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Canary => "canary",
        }
    }
}

/// Manifest published alongside the release, in the format the pipeline already generates.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    pub platforms: std::collections::HashMap<String, PlatformRelease>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlatformRelease {
    pub signature: String,
    pub url: String,
}

/// Result of an update query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Availability {
    pub available: bool,
    pub current: String,
    pub latest: String,
    pub notes: String,
}

pub struct Updater {
    client: reqwest::Client,
    current: Version,
}

impl Updater {
    pub fn new(current_version: &str) -> Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .user_agent(RELEASE_USER_AGENT)
                .build()
                .context("Failed to prepare the update client")?,
            current: Version::parse(current_version)
                .with_context(|| format!("Invalid current version: {current_version}"))?,
        })
    }

    pub async fn check(&self, channel: Channel) -> Result<Availability> {
        let manifest = self.manifest(channel).await?;
        let latest = Version::parse(manifest.version.trim_start_matches('v'))
            .with_context(|| format!("Invalid published version: {}", manifest.version))?;

        Ok(Availability {
            available: latest > self.current,
            current: self.current.to_string(),
            latest: latest.to_string(),
            notes: manifest.notes,
        })
    }

    /// Downloads the installer for the current platform and only returns the path after
    /// the signature checks out. A file with an invalid signature is discarded.
    pub async fn download(&self, channel: Channel, destination: &Path) -> Result<PathBuf> {
        let manifest = self.manifest(channel).await?;
        let release = manifest
            .platforms
            .get(platform_key())
            .ok_or_else(|| anyhow!("No artifact published for {}", platform_key()))?;

        let bytes = self
            .client
            .get(&release.url)
            .send()
            .await
            .with_context(|| format!("Failed to download {}", release.url))?
            .error_for_status()
            .with_context(|| format!("Error response when downloading {}", release.url))?
            .bytes()
            .await
            .context("Failed to read the update body")?;

        verify(&bytes, &release.signature)?;

        let file_name = file_name_of(&release.url);
        let path = destination.join(file_name);
        std::fs::create_dir_all(destination).ok();
        std::fs::write(&path, &bytes)
            .with_context(|| format!("Failed to write {}", path.display()))?;

        Ok(path)
    }

    async fn manifest(&self, channel: Channel) -> Result<Manifest> {
        self.client
            .get(channel.manifest_url())
            .send()
            .await
            .context("Failed to query the version manifest")?
            .error_for_status()
            .context("Error response when querying the manifest")?
            .json()
            .await
            .context("Invalid version manifest")
    }
}

/// Checks the artifact's minisign signature against the embedded public key.
pub fn verify(bytes: &[u8], signature: &str) -> Result<()> {
    // `decode` expects the whole file: comment on the first line, key on the
    // second. Passing only the key makes the comment be read as the key.
    let key = PublicKey::decode(RELEASE_PUBLIC_KEY)
        .map_err(|error| anyhow!("Invalid release public key: {error}"))?;

    let signature = Signature::decode(signature)
        .map_err(|error| anyhow!("Invalid update signature: {error}"))?;

    key.verify(bytes, &signature, false)
        .map_err(|_| anyhow!("The update does not match the published signature"))
}

/// Platform key in the manifest, in the format the pipeline already uses.
pub fn platform_key() -> &'static str {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x86_64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "darwin-aarch64"
    } else if cfg!(target_os = "macos") {
        "darwin-x86_64"
    } else {
        "linux-x86_64"
    }
}

fn file_name_of(url: &str) -> String {
    url.rsplit('/')
        .find(|part| !part.is_empty())
        .and_then(|name| name.split('?').next())
        .unwrap_or("openptl-update")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_labels_round_trip() {
        assert_eq!(Channel::from_label("canary"), Channel::Canary);
        assert_eq!(Channel::from_label("CANARY"), Channel::Canary);
        assert_eq!(Channel::from_label("stable"), Channel::Stable);
        assert_eq!(Channel::from_label("qualquer coisa"), Channel::Stable);
        assert_eq!(Channel::Canary.label(), "canary");
    }

    #[test]
    fn channels_point_at_different_manifests() {
        assert_ne!(
            Channel::Stable.manifest_url(),
            Channel::Canary.manifest_url()
        );
    }

    #[test]
    fn a_tampered_artifact_is_refused() {
        // Syntactically valid signature, content that does not match.
        let signature = concat!(
            "untrusted comment: signature from minisign secret key\n",
            "RUSBfjuAckIwbomZ1kfmZ0Jf1RTLNb0ry0jJ2P8SqfXCFN8UyBEHkkZbrKNMTs1a",
            "Cq6kbYzHo2xUlx1fMv0ByBHqfDgcnwv5xgg=\n",
            "trusted comment: timestamp:0\n",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "0000000000000000000000000000000000000000000000000000000000000000\n"
        );

        let outcome = verify(b"binario adulterado", signature);
        assert!(outcome.is_err(), "a divergent signature must be refused");
    }

    #[test]
    fn a_malformed_signature_is_refused() {
        assert!(verify(b"qualquer coisa", "nao e uma assinatura").is_err());
    }

    #[test]
    fn the_embedded_public_key_is_readable() {
        assert!(
            PublicKey::decode(RELEASE_PUBLIC_KEY).is_ok(),
            "the embedded public key must be decodable"
        );
    }

    /// The key must stay the same one that signed the releases already
    /// published; swapping it by accident would invalidate all of them at once.
    #[test]
    fn the_public_key_matches_the_one_used_by_the_published_releases() {
        assert!(
            RELEASE_PUBLIC_KEY.contains("RWSBfjuAckIwbu3kj/A7fXPqRAm0U4Vdh6hB//vYmtuMTglvEJrhxqZx")
        );
    }

    #[test]
    fn the_artifact_name_comes_from_the_url() {
        assert_eq!(
            file_name_of("https://exemplo.com/releases/OpenPtl_1.2.3_x64.msi"),
            "OpenPtl_1.2.3_x64.msi"
        );
        assert_eq!(file_name_of("https://exemplo.com/a.msi?token=abc"), "a.msi");
    }

    #[test]
    fn the_platform_key_is_one_of_the_published_ones() {
        let known = [
            "windows-x86_64",
            "darwin-aarch64",
            "darwin-x86_64",
            "linux-x86_64",
        ];
        assert!(known.contains(&platform_key()));
    }
}

/// Chosen channel, kept in a plain file next to the vault.
///
/// Deliberately outside `profile.bin`: that file is positional, and a new
/// field would invalidate the existing vaults. The channel is also not a
/// secret, so it does not need the vault's protection.
pub fn read_channel(directory: &Path) -> Channel {
    std::fs::read_to_string(directory.join(CHANNEL_FILE_NAME))
        .map(|label| Channel::from_label(&label))
        .unwrap_or_default()
}

pub fn write_channel(directory: &Path, channel: Channel) -> Result<()> {
    std::fs::create_dir_all(directory).ok();
    let path = directory.join(CHANNEL_FILE_NAME);
    std::fs::write(&path, channel.label())
        .with_context(|| format!("Failed to write {}", path.display()))
}

const CHANNEL_FILE_NAME: &str = "update-channel";

#[cfg(test)]
mod channel_tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn the_channel_survives_a_round_trip() {
        let directory = tempdir().expect("temp dir");
        write_channel(directory.path(), Channel::Canary).expect("write");
        assert_eq!(read_channel(directory.path()), Channel::Canary);
    }

    #[test]
    fn a_missing_file_means_stable() {
        let directory = tempdir().expect("temp dir");
        assert_eq!(read_channel(directory.path()), Channel::Stable);
    }

    #[test]
    fn unknown_content_falls_back_to_stable() {
        let directory = tempdir().expect("temp dir");
        std::fs::write(directory.path().join(CHANNEL_FILE_NAME), "lixo").expect("write");
        assert_eq!(read_channel(directory.path()), Channel::Stable);
    }
}
