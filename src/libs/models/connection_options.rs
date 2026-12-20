//! Everything about a connection that is not its address.
//!
//! In a file of its own, `connection_options.bin`, and not as fields of
//! `ConnectionProfile`: the local format is positional, so a field added to a
//! struct that is already on disk invalidates every existing vault. This is
//! the same reason `known_hosts.bin` and `notes.bin` are separate, and it
//! matters more here than anywhere else, because a settings file is the one
//! file that is certain to keep growing.
//!
//! The struct is still positional once written, so the vault reader falls
//! back to rebuilding this file from the mutation log — which is JSON, and
//! therefore survives a new field — exactly as `groups.bin` does.
//!
//! **Empty means "whatever the library chooses".** Not a copy of the default:
//! a stored default freezes a choice the person never made, and improving the
//! default later would not reach anyone who had ever opened the screen.

use serde::{Deserialize, Serialize};

/// What this build writes. Read for the benefit of a future reader, which
/// may have to treat an older payload differently.
pub const CONNECTION_OPTIONS_VERSION: u32 = 1;

/// The settings of one connection, keyed by the connection's id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionOptions {
    pub id: String,

    // -- Authentication ------------------------------------------------
    /// Offer the keys held by the system's SSH agent.
    #[serde(default)]
    pub use_agent: bool,
    /// Answer the server's keyboard-interactive prompts with the stored
    /// password. Some servers offer only this, never plain password auth.
    #[serde(default)]
    pub keyboard_interactive: bool,

    // -- Session -------------------------------------------------------
    /// What `TERM` says. Empty leaves the build's own default.
    #[serde(default)]
    pub terminal_type: String,
    /// Variables requested before the shell starts. A server may refuse any
    /// of them: `AcceptEnv` decides, not us.
    #[serde(default)]
    pub environment: Vec<EnvironmentVariable>,
    /// Run this the moment the session opens.
    #[serde(default)]
    pub command_on_connect: String,
    /// Where the file browser starts. The profile has carried this field for
    /// a long time and nothing ever read it.
    #[serde(default)]
    pub start_directory: String,

    // -- Network -------------------------------------------------------
    /// Zero means "no limit of ours"; the operating system still has one.
    #[serde(default)]
    pub connect_timeout_seconds: u32,
    /// Silence after which a keepalive goes out. Zero turns it off, which is
    /// how a connection behind a NAT dies without anyone noticing.
    #[serde(default)]
    pub keepalive_seconds: u32,
    /// Unanswered keepalives before the connection is given up.
    #[serde(default)]
    pub keepalive_max: u32,
    /// Silence after which the connection is dropped. Zero never drops.
    #[serde(default)]
    pub inactivity_timeout_seconds: u32,
    /// Send small packets at once instead of waiting to fill one. It is what
    /// makes typing feel immediate, and it costs bandwidth.
    #[serde(default)]
    pub tcp_nodelay: bool,
    /// Ask for zlib. The server decides whether it happens.
    #[serde(default)]
    pub compression: bool,
    /// Flow-control window and largest packet. Zero leaves the default.
    #[serde(default)]
    pub window_size: u32,
    #[serde(default)]
    pub maximum_packet_size: u32,
    /// Re-exchange keys after this much data or this much time. Zero leaves
    /// the library's limits, which already follow the RFC's advice.
    #[serde(default)]
    pub rekey_bytes: u64,
    #[serde(default)]
    pub rekey_seconds: u32,

    // -- Algorithms ----------------------------------------------------
    /// Empty means the library's order, which is the safe one. A list here
    /// REPLACES it, so a short list is a narrowing and can make a server
    /// unreachable — which is the point, when that is what you want.
    #[serde(default)]
    pub key_exchange: Vec<String>,
    #[serde(default)]
    pub ciphers: Vec<String>,
    #[serde(default)]
    pub macs: Vec<String>,
    #[serde(default)]
    pub host_keys: Vec<String>,

    // -- Getting there -------------------------------------------------
    #[serde(default)]
    pub proxy: Proxy,
    /// Tunnels opened once the session is up.
    ///
    /// One field holding the whole list, so two devices editing different
    /// tunnels of the same connection resolve as last-writer-wins over the
    /// list rather than merging into something neither of them wrote.
    #[serde(default)]
    pub forwards: Vec<Forward>,
}

/// One `KEY=value` asked of the server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentVariable {
    pub name: String,
    pub value: String,
}

/// How to reach the server when it is not directly reachable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyKind {
    #[default]
    Direct,
    /// Open an SSH session to another SAVED connection and tunnel through it.
    ///
    /// By connection id rather than by address and credential: the jump host
    /// is a server the person already trusts and already has a key for, and
    /// retyping its credential here would mean a second copy of a secret
    /// that then has to be rotated twice.
    Jump,
    Http,
    Socks5,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proxy {
    #[serde(default)]
    pub kind: ProxyKind,
    /// For `Jump`: which saved connection to go through.
    #[serde(default)]
    pub connection_id: String,
    /// For `Http` and `Socks5`.
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    /// A port here becomes a port there.
    #[default]
    Local,
    /// A port there becomes a port here.
    Remote,
    /// A SOCKS5 proxy here, whose destination each client chooses.
    Dynamic,
}

/// One tunnel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forward {
    pub id: String,
    #[serde(default)]
    pub kind: ForwardKind,
    /// Off keeps the definition without opening it, which is what you want
    /// for the tunnel you need once a month.
    #[serde(default)]
    pub enabled: bool,
    /// Where to listen. Empty means `127.0.0.1`, and that default is the
    /// safe one: `0.0.0.0` offers the tunnel to the whole network.
    #[serde(default)]
    pub bind_host: String,
    #[serde(default)]
    pub bind_port: u16,
    /// Where it comes out. Unused by `Dynamic`, which asks each client.
    #[serde(default)]
    pub target_host: String,
    #[serde(default)]
    pub target_port: u16,
}

impl Forward {
    /// Where to listen, with the safe default filled in.
    pub fn bind_address(&self) -> &str {
        if self.bind_host.is_empty() {
            "127.0.0.1"
        } else {
            &self.bind_host
        }
    }

    /// Whether the tunnel can actually be opened as written.
    pub fn is_complete(&self) -> bool {
        if self.bind_port == 0 {
            return false;
        }
        match self.kind {
            ForwardKind::Dynamic => true,
            _ => !self.target_host.is_empty() && self.target_port != 0,
        }
    }
}

/// What `connection_options.bin` holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionOptionsPayload {
    pub version: u32,
    pub options: Vec<ConnectionOptions>,
}

impl Default for ConnectionOptionsPayload {
    fn default() -> Self {
        Self {
            version: CONNECTION_OPTIONS_VERSION,
            options: Vec::new(),
        }
    }
}

impl ConnectionOptionsPayload {
    /// The settings of a connection, or the defaults for one never opened.
    pub fn for_connection(&self, id: &str) -> ConnectionOptions {
        self.options
            .iter()
            .find(|held| held.id == id)
            .cloned()
            .unwrap_or_else(|| ConnectionOptions {
                id: id.to_string(),
                ..ConnectionOptions::default()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_nobody_configured_gets_the_defaults() {
        let payload = ConnectionOptionsPayload::default();
        let options = payload.for_connection("abc");
        assert_eq!(options.id, "abc");
        assert_eq!(
            options,
            ConnectionOptions {
                id: "abc".into(),
                ..ConnectionOptions::default()
            }
        );
    }

    /// Every numeric default is zero, and zero means "the library decides".
    /// A stored default would freeze today's choice into vaults forever.
    #[test]
    fn nothing_is_set_until_someone_sets_it() {
        let options = ConnectionOptions::default();
        assert_eq!(options.keepalive_seconds, 0);
        assert_eq!(options.window_size, 0);
        assert_eq!(options.rekey_bytes, 0);
        assert!(options.ciphers.is_empty());
        assert_eq!(options.proxy.kind, ProxyKind::Direct);
    }

    #[test]
    fn a_tunnel_listens_on_the_loopback_unless_told_otherwise() {
        let mut forward = Forward::default();
        assert_eq!(forward.bind_address(), "127.0.0.1");
        forward.bind_host = "0.0.0.0".into();
        assert_eq!(forward.bind_address(), "0.0.0.0");
    }

    #[test]
    fn a_tunnel_without_a_destination_is_not_complete() {
        let mut forward = Forward {
            kind: ForwardKind::Local,
            bind_port: 8080,
            ..Forward::default()
        };
        assert!(!forward.is_complete());
        forward.target_host = "10.0.0.1".into();
        forward.target_port = 80;
        assert!(forward.is_complete());
    }

    /// A SOCKS proxy has no fixed destination: each client names its own.
    #[test]
    fn a_dynamic_tunnel_needs_only_a_port() {
        let forward = Forward {
            kind: ForwardKind::Dynamic,
            bind_port: 1080,
            ..Forward::default()
        };
        assert!(forward.is_complete());
    }
}
