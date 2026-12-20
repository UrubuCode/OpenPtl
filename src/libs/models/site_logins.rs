use super::secret::SecretString;
use serde::{Deserialize, Serialize};

/// How far an address applies. The order defines the binary format of
/// `site_logins.bin`: new variants go at the end.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SiteMatch {
    /// `example.com` also applies on `account.example.com`.
    #[default]
    BaseDomain,
    /// Only the exact address, with the port.
    Host,
    /// Kept for lookup; never offered to a site.
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SiteUri {
    /// Normalized origin, `https://example.com`. No path or query: they do not
    /// help comparing and sometimes carry a secret.
    pub uri: String,
    #[serde(default)]
    pub matching: SiteMatch,
}

/// A site login.
///
/// The on-disk format is positional, so the set of fields is closed here.
/// Data that shows up later, like a passkey, goes into another `.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct SiteLogin {
    pub id: String,
    pub title: String,
    pub username: String,
    pub password: SecretString,
    pub totp: SecretString,
    pub notes: SecretString,
    pub uris: Vec<SiteUri>,
    pub favorite: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// What the list shows. No secret at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteLoginSummary {
    pub id: String,
    pub title: String,
    pub username: String,
    pub uris: Vec<SiteUri>,
    pub has_totp: bool,
    pub favorite: bool,
}

/// Contents of `site_logins.bin`. Its own file, like the notes one, so as not
/// to touch the positional layout of `profile.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SiteLoginsBinPayload {
    pub version: u32,
    pub logins: Vec<SiteLogin>,
}
