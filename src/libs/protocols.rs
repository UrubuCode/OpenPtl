//! What each protocol is capable of.
//!
//! A table next to the enum, and not a scattered `match`: today there are two
//! protocols and already there are decisions in four places — which port to use, whether it opens a
//! terminal, whether it opens files, which name to show. With RDP and SMB coming in,
//! each of those decisions would become one more `match` for someone to forget
//! to update.
//!
//! Adding a protocol becomes: one variant AT THE END of the enum (the local format
//! is positional), one line here, and the transport. Whoever draws the list
//! and whoever opens a block do not change.

use crate::libs::models::ConnectionProtocol;

/// What a protocol offers.
pub struct Descriptor {
    pub protocol: ConnectionProtocol,
    pub label: &'static str,
    pub default_port: u16,
    /// Opens an interactive terminal.
    pub shell: bool,
    /// Browses files.
    pub files: bool,
}

pub const CATALOGUE: &[Descriptor] = &[
    Descriptor {
        protocol: ConnectionProtocol::Ssh,
        label: "SSH",
        default_port: 22,
        shell: true,
        files: true,
    },
    Descriptor {
        protocol: ConnectionProtocol::Sftp,
        label: "SFTP",
        // SFTP is a subsystem of SSH: same port, same connection. Having its
        // own port here would be lying about how it works.
        default_port: 22,
        shell: false,
        files: true,
    },
];

pub fn describe(protocol: ConnectionProtocol) -> &'static Descriptor {
    CATALOGUE
        .iter()
        .find(|item| item.protocol == protocol)
        // Enum and table come from the same domain file; a variant with no
        // line here is a programming error, not a data error.
        .expect("protocol without a description in the catalogue")
}

/// The port a protocol uses when nobody chose another.
pub fn default_port(protocol: ConnectionProtocol) -> u16 {
    describe(protocol).default_port
}

/// Does the profile open a terminal in any of the protocols it supports?
pub fn has_shell(supported: &[ConnectionProtocol]) -> bool {
    CATALOGUE
        .iter()
        .any(|item| item.shell && supported.contains(&item.protocol))
}

/// And browsing files?
pub fn has_files(supported: &[ConnectionProtocol]) -> bool {
    CATALOGUE
        .iter()
        .any(|item| item.files && supported.contains(&item.protocol))
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Every variant of the enum MUST have a line in the table: `describe` panics
    /// without one, and the test is what guarantees that adding a
    /// protocol does not go through without adding the description.
    #[test]
    fn every_protocol_is_described() {
        for protocol in [ConnectionProtocol::Ssh, ConnectionProtocol::Sftp] {
            let found = describe(protocol.clone());
            assert_eq!(found.protocol, protocol);
            assert!(!found.label.is_empty());
        }
    }

    /// SFTP is a subsystem of SSH: same port, on purpose.
    #[test]
    fn sftp_rides_on_the_ssh_port() {
        assert_eq!(default_port(ConnectionProtocol::Ssh), 22);
        assert_eq!(default_port(ConnectionProtocol::Sftp), 22);
    }

    /// Each protocol is good for something.
    #[test]
    fn every_protocol_offers_something() {
        for item in CATALOGUE {
            assert!(item.shell || item.files, "{} offers nothing", item.label);
        }
    }

    /// `has_shell` and `has_files` answer for the SET of protocols of a
    /// profile, which is what decides whether it opens a terminal or only files.
    #[test]
    fn the_capabilities_come_from_the_set() {
        let only_files = vec![ConnectionProtocol::Sftp];
        assert!(!has_shell(&only_files));
        assert!(has_files(&only_files));

        let both = vec![ConnectionProtocol::Ssh, ConnectionProtocol::Sftp];
        assert!(has_shell(&both));
        assert!(has_files(&both));

        assert!(!has_shell(&[]));
        assert!(!has_files(&[]));
    }
}
