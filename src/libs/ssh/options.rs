//! A connection's stored settings, turned into what the library wants.
//!
//! The rule is the model's own: zero and the empty list mean "leave the
//! library's default". Nothing here writes today's default into a `Config`,
//! so a better default in a later russh reaches everyone who never changed it.

use std::borrow::Cow;
use std::time::Duration;

use russh::client::Config;
use russh::{compression, Limits};

use super::algorithms;
use crate::libs::models::ConnectionOptions;

/// The ceiling the code has always put on one TCP attempt. Kept when the
/// person set nothing: removing it would let a dead address hang a block.
const DEFAULT_REACH_LIMIT: Duration = Duration::from_secs(10);

/// The largest value `Limits::new` accepts without risking nonce reuse.
const REKEY_CEILING: u64 = 1 << 30;

/// How long one TCP attempt may take.
pub fn reach_limit(options: &ConnectionOptions) -> Duration {
    match options.connect_timeout_seconds {
        0 => DEFAULT_REACH_LIMIT,
        seconds => Duration::from_secs(u64::from(seconds)),
    }
}

/// The configuration for one connection.
///
/// `known_types` are the host-key types the vault already holds for this
/// destination. They go first, because a server known by its ed25519 key may
/// otherwise negotiate ecdsa and show "unknown host" though the key matches.
///
/// **When the person's host-key list leaves out a type the vault knows**, the
/// person wins: the type is NOT added back. Re-adding it would silently
/// undo a narrowing made on purpose (for example refusing SHA-1 RSA). The
/// price is that such a server may present another key, which the verifier
/// then treats as unknown or changed and asks about, as it always does.
pub fn client_config(options: &ConnectionOptions, known_types: &[String]) -> Config {
    let mut config = Config::default();

    if options.keepalive_seconds > 0 {
        config.keepalive_interval = Some(Duration::from_secs(options.keepalive_seconds.into()));
    }
    if options.keepalive_max > 0 {
        config.keepalive_max = options.keepalive_max as usize;
    }
    if options.inactivity_timeout_seconds > 0 {
        config.inactivity_timeout = Some(Duration::from_secs(
            options.inactivity_timeout_seconds.into(),
        ));
    }
    config.nodelay = options.tcp_nodelay;
    if options.window_size > 0 {
        config.window_size = options.window_size;
    }
    if options.maximum_packet_size > 0 {
        config.maximum_packet_size = options.maximum_packet_size;
    }
    config.limits = limits(options);

    let mut preferred = config.preferred.clone();
    if !options.key_exchange.is_empty() {
        let chosen = algorithms::kex_names(&options.key_exchange);
        // Only the markers left means every chosen name was unknown here.
        if chosen.len() > algorithms::kex_markers().len() {
            preferred.kex = Cow::Owned(chosen);
        }
    }
    if let Some(chosen) = non_empty(algorithms::cipher_names(&options.ciphers)) {
        preferred.cipher = Cow::Owned(chosen);
    }
    if let Some(chosen) = non_empty(algorithms::mac_names(&options.macs)) {
        preferred.mac = Cow::Owned(chosen);
    }
    let base = non_empty(algorithms::host_key_algorithms(&options.host_keys))
        .unwrap_or_else(|| preferred.key.to_vec());
    preferred.key = Cow::Owned(known_first(base, known_types));
    if options.compression {
        preferred.compression = Cow::Owned(vec![
            compression::ZLIB,
            compression::ZLIB_LEGACY,
            compression::NONE,
        ]);
    }
    config.preferred = preferred;
    config
}

fn non_empty<T>(list: Vec<T>) -> Option<Vec<T>> {
    (!list.is_empty()).then_some(list)
}

/// Moves the types the vault knows to the front, keeping only those present.
fn known_first(
    base: Vec<russh::keys::Algorithm>,
    known_types: &[String],
) -> Vec<russh::keys::Algorithm> {
    let mut ordered = Vec::with_capacity(base.len());
    for name in known_types {
        if let Some(found) = base.iter().find(|algorithm| algorithm.to_string() == *name) {
            if !ordered.contains(found) {
                ordered.push(found.clone());
            }
        }
    }
    for algorithm in base {
        if !ordered.contains(&algorithm) {
            ordered.push(algorithm);
        }
    }
    ordered
}

fn limits(options: &ConnectionOptions) -> Limits {
    let mut limits = Limits::default();
    if options.rekey_bytes > 0 {
        let bytes = options.rekey_bytes.min(REKEY_CEILING) as usize;
        limits.rekey_write_limit = bytes;
        limits.rekey_read_limit = bytes;
    }
    if options.rekey_seconds > 0 {
        limits.rekey_time_limit = Duration::from_secs(options.rekey_seconds.into());
    }
    limits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_options_leave_the_library_defaults() {
        let config = client_config(&ConnectionOptions::default(), &[]);
        let library = Config::default();
        assert_eq!(config.keepalive_interval, library.keepalive_interval);
        assert_eq!(config.keepalive_max, library.keepalive_max);
        assert_eq!(config.window_size, library.window_size);
        assert_eq!(config.preferred.cipher, library.preferred.cipher);
        assert_eq!(config.preferred.kex, library.preferred.kex);
        assert_eq!(config.preferred.key, library.preferred.key);
    }

    #[test]
    fn a_chosen_cipher_list_replaces_the_default_and_drops_unknown_names() {
        let options = ConnectionOptions {
            ciphers: vec!["aes256-ctr".into(), "from-the-future".into()],
            ..ConnectionOptions::default()
        };
        let config = client_config(&options, &[]);
        assert_eq!(config.preferred.cipher.len(), 1);
    }

    #[test]
    fn a_list_of_only_unknown_names_falls_back_to_the_default() {
        let options = ConnectionOptions {
            macs: vec!["from-the-future".into()],
            ..ConnectionOptions::default()
        };
        let config = client_config(&options, &[]);
        assert_eq!(config.preferred.mac, Config::default().preferred.mac);
    }

    #[test]
    fn the_known_host_key_type_goes_first_but_never_back_in_when_excluded() {
        let options = ConnectionOptions {
            host_keys: vec!["rsa-sha2-512".into(), "ssh-ed25519".into()],
            ..ConnectionOptions::default()
        };
        let known = vec!["ssh-ed25519".to_string(), "ecdsa-sha2-nistp256".to_string()];
        let config = client_config(&options, &known);
        let names: Vec<String> = config.preferred.key.iter().map(|a| a.to_string()).collect();
        assert_eq!(names, vec!["ssh-ed25519", "rsa-sha2-512"]);
    }

    #[test]
    fn the_connect_timeout_keeps_the_old_ceiling_when_unset() {
        assert_eq!(
            reach_limit(&ConnectionOptions::default()),
            DEFAULT_REACH_LIMIT
        );
        let options = ConnectionOptions {
            connect_timeout_seconds: 3,
            ..ConnectionOptions::default()
        };
        assert_eq!(reach_limit(&options), Duration::from_secs(3));
    }
}
