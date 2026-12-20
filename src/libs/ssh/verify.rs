//! Host key verification, in memory, against the vault's list.
//!
//! The plain `known_hosts` file used to be materialized on disk while the vault
//! was open, and any process of the same user could append a line: the
//! connection then accepted that host without asking anything, and the
//! additive capture carried the line into the vault and to every device.
//!
//! Here there is no file. The decision comes from the decrypted list, and the
//! result tells the caller what to do — accept, ask the user, or refuse.

use russh::keys::PublicKey;

use crate::libs::known_hosts::{known_host_token, TrustedHost};

/// What to do with the key the server presented.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostVerdict {
    /// The key is already in the vault for this host. Proceeds without asking.
    Trusted,
    /// A host with no key of this type. Needs the user's confirmation.
    Unknown { fingerprint: String },
    /// There is a key of this type for this host, and it is a DIFFERENT one.
    ///
    /// This is not "unknown": it is the situation where OpenSSH shouts. It may be
    /// a legitimate rotation of the server's key, and it may be a man in the
    /// middle. The interface has to say which of the two, and never treat it as
    /// something new.
    Changed {
        fingerprint: String,
        known_fingerprint: String,
    },
    /// The key is marked as revoked in the vault.
    Revoked { fingerprint: String },
}

/// Decides the fate of a host key.
///
/// `hosts` is the vault's live list; `host` and `port` are the destination the
/// user asked for, not what the server claims to be.
pub fn verify_host_key(
    hosts: &[TrustedHost],
    host: &str,
    port: u16,
    presented: &PublicKey,
) -> HostVerdict {
    let token = known_host_token(host, port);
    let key_type = presented.algorithm().to_string();
    let encoded = encode_key(presented);
    let fingerprint = fingerprint_of(presented);

    // Only the records of this host. Matching is by the canonical token, so
    // `[host]:port` and the implicit port 22 match the way OpenSSH expects.
    let for_host: Vec<&TrustedHost> = hosts
        .iter()
        .filter(|entry| known_host_token(&entry.host, entry.port) == token)
        .collect();

    if let Some(exact) = for_host
        .iter()
        .find(|entry| entry.key_type == key_type && entry.key == encoded)
    {
        if exact.marker == "@revoked" {
            return HostVerdict::Revoked { fingerprint };
        }
        return HostVerdict::Trusted;
    }

    // Same host, same algorithm, different key: it changed.
    if let Some(other) = for_host.iter().find(|entry| entry.key_type == key_type) {
        return HostVerdict::Changed {
            fingerprint,
            known_fingerprint: fingerprint_of_encoded(&other.key_type, &other.key),
        };
    }

    HostVerdict::Unknown { fingerprint }
}

/// Preference order of host keys for an already known destination.
///
/// Without this, a server the vault knows by its ed25519 key may negotiate
/// ecdsa and the user sees "unknown host" when the key actually matches.
/// OpenSSH does the same: it offers first what is already in known_hosts.
pub fn preferred_key_types(hosts: &[TrustedHost], host: &str, port: u16) -> Vec<String> {
    let token = known_host_token(host, port);
    let mut out: Vec<String> = Vec::new();

    for entry in hosts {
        if known_host_token(&entry.host, entry.port) != token {
            continue;
        }
        if entry.marker == "@revoked" || out.contains(&entry.key_type) {
            continue;
        }
        out.push(entry.key_type.clone());
    }
    out
}

/// The record to write when the user accepts the key.
pub fn trusted_from(host: &str, port: u16, presented: &PublicKey) -> TrustedHost {
    TrustedHost {
        host: host.to_string(),
        port,
        key_type: presented.algorithm().to_string(),
        key: encode_key(presented),
        marker: String::new(),
    }
}

/// Base64 of the key blob, as it appears on a `known_hosts` line.
fn encode_key(key: &PublicKey) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    STANDARD.encode(key.to_bytes().unwrap_or_default())
}

/// Fingerprint in the format OpenSSH shows: `SHA256:...`.
pub fn fingerprint_of(key: &PublicKey) -> String {
    key.fingerprint(Default::default()).to_string()
}

fn fingerprint_of_encoded(key_type: &str, encoded: &str) -> String {
    let line = format!("{} {}", key_type, encoded);
    PublicKey::from_openssh(&line)
        .map(|key| fingerprint_of(&key))
        .unwrap_or_else(|_| "desconhecida".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real, fixed public keys. They are not generated in the test because the RNG of
    /// `ssh-key` is from a different `rand_core` version than the project's, and a
    /// public key is not a secret: fixing them makes the test deterministic.
    const ED25519_A: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIO4d3EuslwxCa1W83k7OkxvRItjniUVhuLApZquyLkOc";
    const ED25519_B: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEVw/iUK1gjwHK/LKeLv/kqRnp4lcqUDJsMOjS0s/ph8";

    fn key(openssh: &str) -> PublicKey {
        PublicKey::from_openssh(openssh).expect("valid test key")
    }

    fn trusted(host: &str, port: u16, openssh: &str) -> TrustedHost {
        trusted_from(host, port, &key(openssh))
    }

    #[test]
    fn a_known_key_is_trusted_without_asking() {
        let hosts = vec![trusted("srv.exemplo", 22, ED25519_A)];
        assert_eq!(
            verify_host_key(&hosts, "srv.exemplo", 22, &key(ED25519_A)),
            HostVerdict::Trusted
        );
    }

    /// A host with no recorded key: it has to ask, never accept.
    #[test]
    fn an_unseen_host_must_be_confirmed() {
        match verify_host_key(&[], "novo.exemplo", 22, &key(ED25519_A)) {
            HostVerdict::Unknown { fingerprint } => {
                assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");
            }
            outro => panic!("esperava Unknown, veio {outro:?}"),
        }
    }

    /// A changed key must NOT become "unknown host".
    ///
    /// It is the situation where OpenSSH shouts: it may be a legitimate rotation of
    /// the server, it may be a man in the middle. Treating it as new would make the
    /// interface ask for a trivial confirmation in the most dangerous case.
    #[test]
    fn a_changed_key_is_not_reported_as_unknown() {
        let hosts = vec![trusted("srv.exemplo", 22, ED25519_A)];

        match verify_host_key(&hosts, "srv.exemplo", 22, &key(ED25519_B)) {
            HostVerdict::Changed {
                fingerprint,
                known_fingerprint,
            } => {
                assert_ne!(fingerprint, known_fingerprint);
                assert!(known_fingerprint.starts_with("SHA256:"));
            }
            outro => panic!("esperava Changed, veio {outro:?}"),
        }
    }

    /// The port is part of the host's identity.
    #[test]
    fn the_port_is_part_of_the_host_identity() {
        let hosts = vec![trusted("srv.exemplo", 22, ED25519_A)];

        assert_eq!(
            verify_host_key(&hosts, "srv.exemplo", 22, &key(ED25519_A)),
            HostVerdict::Trusted
        );
        assert!(matches!(
            verify_host_key(&hosts, "srv.exemplo", 2222, &key(ED25519_A)),
            HostVerdict::Unknown { .. }
        ));
    }

    /// A revoked key is not accepted, even though it is in the vault.
    #[test]
    fn a_revoked_key_is_refused() {
        let mut registro = trusted("srv.exemplo", 22, ED25519_A);
        registro.marker = "@revoked".to_string();

        assert!(matches!(
            verify_host_key(&[registro], "srv.exemplo", 22, &key(ED25519_A)),
            HostVerdict::Revoked { .. }
        ));
    }

    /// A key of ANOTHER host does not serve, even though it is in the vault.
    #[test]
    fn a_key_from_another_host_does_not_count() {
        let hosts = vec![trusted("outro.exemplo", 22, ED25519_A)];
        assert!(matches!(
            verify_host_key(&hosts, "srv.exemplo", 22, &key(ED25519_A)),
            HostVerdict::Unknown { .. }
        ));
    }

    /// The preference order puts first what the vault already knows.
    ///
    /// Without this, a server known by its ed25519 key could negotiate ecdsa and
    /// the user would see "unknown host" with the key matching.
    #[test]
    fn preferred_types_lead_with_what_the_vault_knows() {
        let hosts = vec![trusted("srv.exemplo", 22, ED25519_A)];

        assert_eq!(
            preferred_key_types(&hosts, "srv.exemplo", 22),
            vec!["ssh-ed25519".to_string()]
        );
        assert!(preferred_key_types(&hosts, "outro.exemplo", 22).is_empty());
    }

    /// A revoked key does not enter the negotiation preference.
    #[test]
    fn a_revoked_type_is_not_preferred() {
        let mut registro = trusted("srv.exemplo", 22, ED25519_A);
        registro.marker = "@revoked".to_string();
        assert!(preferred_key_types(&[registro], "srv.exemplo", 22).is_empty());
    }

    /// What goes to the vault reproduces the presented key.
    #[test]
    fn the_stored_record_round_trips() {
        let apresentada = key(ED25519_A);
        let registro = trusted_from("srv.exemplo", 2222, &apresentada);

        assert_eq!(registro.port, 2222);
        assert_eq!(registro.key_type, "ssh-ed25519");
        assert_eq!(
            verify_host_key(&[registro], "srv.exemplo", 2222, &apresentada),
            HostVerdict::Trusted
        );
    }
}
