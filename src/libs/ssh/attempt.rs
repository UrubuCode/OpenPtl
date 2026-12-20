//! What a connection attempt is made of, and how it can fail.
//!
//! Apart from `session.rs` because that file holds the act of connecting —
//! the handshake, the host check, the authentication — and these are the
//! nouns it works with. Splitting them was forced by the 500-line limit, and
//! the line fell here because this is the half that other modules name:
//! `backend`, the proxy path and the interface all speak `ConnectError` and
//! `Credential` without caring how a handshake runs.

use crate::libs::known_hosts::TrustedHost;
use crate::libs::models::SecretString;

/// A host that needs the user's confirmation.
///
/// `changed` separates "never seen this server" from "this server had another
/// key", which the interface is obliged to show in different ways.
#[derive(Debug)]
pub struct UntrustedHost {
    pub host: String,
    pub port: u16,
    pub key_type: String,
    pub fingerprint: String,
    pub known_fingerprint: Option<String>,
    pub changed: bool,
    /// The presented key, ready to become a record if the user accepts.
    pub presented: TrustedHost,
}

/// Why the connection did not go ahead.
///
/// The host variant goes in a `Box`: it is by far the largest, and the happy
/// path should not pay for the size of the error case.
#[derive(Debug)]
pub enum ConnectError {
    HostNotTrusted(Box<UntrustedHost>),
    /// The key is marked as revoked. Nothing is asked.
    HostRevoked {
        host: String,
    },
    /// Network, authentication, or anything else.
    Failed(anyhow::Error),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectError::HostNotTrusted(detail) => {
                if detail.changed {
                    write!(f, "The key of {} has changed", detail.host)
                } else {
                    write!(f, "Host {} is not confirmed yet", detail.host)
                }
            }
            ConnectError::HostRevoked { host, .. } => {
                write!(f, "The key of {} is revoked in your vault", host)
            }
            ConnectError::Failed(error) => write!(f, "{}", error),
        }
    }
}

impl From<anyhow::Error> for ConnectError {
    fn from(error: anyhow::Error) -> Self {
        ConnectError::Failed(error)
    }
}

/// What the session does once it is up, taken from the connection's settings.
#[derive(Debug, Clone, Default)]
pub struct SessionSettings {
    /// Empty keeps the build's own `TERM`.
    pub terminal_type: String,
    /// Asked of the server before the shell. A server may refuse any of them.
    pub environment: Vec<(String, String)>,
    /// Typed into the shell once it is open.
    pub command_on_connect: String,
    /// Where the file browser starts. Empty means the server's own start.
    pub start_directory: String,
}

/// The `TERM` this build has always asked for.
pub(super) const DEFAULT_TERM: &str = "xterm-256color";

/// Where to connect and as whom.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub host: &'a str,
    pub port: u16,
    pub username: &'a str,
}

/// How to authenticate.
pub enum Credential {
    Password(SecretString),
    /// Private key as text, as it comes from the vault, with the passphrase if any.
    PrivateKey {
        key: SecretString,
        passphrase: Option<SecretString>,
        /// The public key, which may be a certificate.
        public: Option<String>,
    },
}
