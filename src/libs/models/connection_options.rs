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

mod sftp;

pub use sftp::{
    SftpConflict, SFTP_BLOCK_KB, SFTP_REPLY_SECONDS, SFTP_REQUESTS, SFTP_SPEED_LIMIT_KB,
};

/// What this build writes. Read for the benefit of a future reader, which
/// may have to treat an older payload differently.
pub const CONNECTION_OPTIONS_VERSION: u32 = 1;

/// Seconds of silence before a keepalive goes out, when none was chosen.
pub const KEEPALIVE_DEFAULT_SECONDS: u32 = 30;

/// The settings of one connection, keyed by the connection's id.
///
/// Several SFTP settings default to ON, so `Default` is written by hand
/// below and each of them carries a `serde(default = ...)` that must agree
/// with it: `connection_options_save` drops a record equal to the default,
/// and a disagreement would store a record of nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionOptions {
    pub id: String,

    // -- Authentication ------------------------------------------------
    // Keyboard-interactive has no switch: it is tried automatically, after
    // a password refusal and only when the server lists the method.
    /// Offer the keys held by the system's SSH agent.
    #[serde(default)]
    pub use_agent: bool,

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

    // -- Network -------------------------------------------------------
    /// Zero means "no limit of ours"; the operating system still has one.
    #[serde(default)]
    pub connect_timeout_seconds: u32,
    /// Seconds of silence before a keepalive goes out.
    ///
    /// **Zero means the default, [`KEEPALIVE_DEFAULT_SECONDS`]**: keepalive
    /// is on unless someone says otherwise, because a connection behind a
    /// NAT dies without anyone noticing. There is deliberately no value that
    /// turns it off; a person who really wants none sets a very large number
    /// (a day is 86400).
    #[serde(default)]
    pub keepalive_seconds: u32,
    // No `tcp_nodelay` switch: it is always on. It is what makes a keystroke
    // leave at once instead of waiting to fill a packet, and the bandwidth
    // it costs is nothing next to typing that lags.
    /// Ask for zlib. The server decides whether it happens.
    #[serde(default)]
    pub compression: bool,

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

    // -- Monitoring ----------------------------------------------------
    /// Show the server's CPU, memory, load and uptime in the block's bar.
    ///
    /// Off by default, because it is a side effect on someone else's machine:
    /// a small command runs there every few seconds, on a channel of its own.
    #[serde(default)]
    pub monitor: bool,
    /// Seconds between samples. Zero means [`MONITOR_DEFAULT_SECONDS`]; see
    /// [`ConnectionOptions::monitor_interval`] for the floor.
    #[serde(default)]
    pub monitor_interval_seconds: u32,

    // -- SFTP ----------------------------------------------------------
    /// Where the file browser starts. Empty falls back to the profile's
    /// `remote_path`. Its own field: one value serving both the terminal and
    /// the files meant that editing one silently edited the other.
    #[serde(default)]
    pub sftp_start_directory: String,
    /// Copy the modification time to the destination.
    #[serde(default = "on")]
    pub sftp_keep_timestamps: bool,
    /// Copy the mode to the destination.
    #[serde(default = "on")]
    pub sftp_keep_permissions: bool,
    /// What to do when the destination exists: `ask`, `overwrite`, `resume`,
    /// `rename` or `skip`. Read through [`ConnectionOptions::sftp_conflict`],
    /// which turns a word from a newer device into `ask`.
    #[serde(default = "ask")]
    pub sftp_on_conflict: String,
    /// Upload to `name.part` and rename on success, so a broken upload never
    /// replaces a working file.
    #[serde(default = "on")]
    pub sftp_temporary_name: bool,
    /// List dotfiles.
    #[serde(default)]
    pub sftp_show_hidden: bool,
    /// Kilobytes per second. Zero is unlimited.
    #[serde(default)]
    pub sftp_speed_limit_kb: u32,
    /// Requests kept in flight. Zero is the library's 16.
    #[serde(default)]
    pub sftp_requests_in_flight: u32,
    /// Size of one write packet in KiB. Zero is the library's 32.
    #[serde(default)]
    pub sftp_block_size_kb: u32,
    /// Seconds to wait for a reply. Zero is the library's 10.
    #[serde(default)]
    pub sftp_reply_timeout_seconds: u32,
    /// Ask the server to commit to disk before reporting success.
    #[serde(default)]
    pub sftp_fsync: bool,
    /// Follow symbolic links instead of treating them as entries.
    #[serde(default)]
    pub sftp_follow_symlinks: bool,
}

fn on() -> bool {
    true
}

fn ask() -> String {
    "ask".to_string()
}

impl Default for ConnectionOptions {
    fn default() -> Self {
        Self {
            id: String::new(),
            use_agent: false,
            terminal_type: String::new(),
            environment: Vec::new(),
            command_on_connect: String::new(),
            connect_timeout_seconds: 0,
            keepalive_seconds: 0,
            compression: false,
            key_exchange: Vec::new(),
            ciphers: Vec::new(),
            macs: Vec::new(),
            host_keys: Vec::new(),
            proxy: Proxy::default(),
            forwards: Vec::new(),
            monitor: false,
            monitor_interval_seconds: 0,
            sftp_start_directory: String::new(),
            sftp_keep_timestamps: on(),
            sftp_keep_permissions: on(),
            sftp_on_conflict: ask(),
            sftp_temporary_name: on(),
            sftp_show_hidden: false,
            sftp_speed_limit_kb: 0,
            sftp_requests_in_flight: 0,
            sftp_block_size_kb: 0,
            sftp_reply_timeout_seconds: 0,
            sftp_fsync: false,
            sftp_follow_symlinks: false,
        }
    }
}
/// The interval used when none was chosen.
pub const MONITOR_DEFAULT_SECONDS: u32 = 5;
/// The shortest interval accepted. A command every second on a shared
/// server is a load nobody asked for.
pub const MONITOR_MIN_SECONDS: u32 = 3;
/// The longest interval accepted: past it the figures are history, not state.
pub const MONITOR_MAX_SECONDS: u32 = 300;

impl ConnectionOptions {
    /// The interval to sample at, with the floor and the ceiling applied.
    pub fn monitor_interval(&self) -> std::time::Duration {
        let seconds = match self.monitor_interval_seconds {
            0 => MONITOR_DEFAULT_SECONDS,
            chosen => chosen.clamp(MONITOR_MIN_SECONDS, MONITOR_MAX_SECONDS),
        };
        std::time::Duration::from_secs(u64::from(seconds))
    }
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
        assert_eq!(options.sftp_block_size_kb, 0);
        assert!(options.ciphers.is_empty());
        assert_eq!(options.proxy.kind, ProxyKind::Direct);
    }

    /// The mistake this catches: a `serde(default = ...)` that disagrees with
    /// the hand-written `Default`. A record read back from the log would then
    /// differ from the default, and `connection_options_save` would store a
    /// record of nothing for every connection.
    #[test]
    fn the_hand_written_default_agrees_with_every_serde_default() {
        let read: ConnectionOptions = serde_json::from_str(r#"{"id":"x"}"#).unwrap();
        let expected = ConnectionOptions {
            id: "x".into(),
            ..ConnectionOptions::default()
        };
        assert_eq!(read, expected);
        assert!(read.sftp_keep_timestamps);
        assert!(read.sftp_keep_permissions);
        assert!(read.sftp_temporary_name);
        assert_eq!(read.sftp_on_conflict, "ask");
    }

    #[test]
    fn the_monitor_is_off_and_never_faster_than_the_floor() {
        let mut options = ConnectionOptions::default();
        assert!(!options.monitor);
        assert_eq!(options.monitor_interval().as_secs(), 5);
        options.monitor_interval_seconds = 1;
        assert_eq!(options.monitor_interval().as_secs(), 3);
        options.monitor_interval_seconds = 99_999;
        assert_eq!(options.monitor_interval().as_secs(), 300);
        options.monitor_interval_seconds = 10;
        assert_eq!(options.monitor_interval().as_secs(), 10);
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
