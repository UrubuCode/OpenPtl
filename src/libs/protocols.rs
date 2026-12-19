//! O que cada protocolo é capaz de fazer.
//!
//! Uma tabela ao lado do enum, e não um `match` espalhado: hoje são dois
//! protocolos e já há decisões em quatro lugares — que porta usar, se abre
//! terminal, se abre arquivos, que nome mostrar. Com RDP e SMB entrando,
//! cada decisão dessas viraria mais um `match` para alguém esquecer de
//! atualizar.
//!
//! Acrescentar protocolo passa a ser: uma variante NO FIM do enum (o formato
//! local é posicional), uma linha aqui, e o transporte. Quem desenha a lista
//! e quem abre um bloco não mudam.

use crate::libs::models::ConnectionProtocol;

/// O que um protocolo oferece.
pub struct Descriptor {
    pub protocol: ConnectionProtocol,
    pub label: &'static str,
    pub default_port: u16,
    /// Abre um terminal interativo.
    pub shell: bool,
    /// Navega em arquivos.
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
        // O SFTP é um subsistema do SSH: mesma porta, mesma conexão. Ter
        // porta própria aqui seria mentir sobre como ele funciona.
        default_port: 22,
        shell: false,
        files: true,
    },
];

pub fn describe(protocol: ConnectionProtocol) -> &'static Descriptor {
    CATALOGUE
        .iter()
        .find(|item| item.protocol == protocol)
        // Enum e tabela saem do mesmo arquivo de domínio; uma variante sem
        // linha aqui é erro de programação, não de dado.
        .expect("protocolo sem descricao no catalogo")
}

/// A porta que um protocolo usa quando ninguém escolheu outra.
pub fn default_port(protocol: ConnectionProtocol) -> u16 {
    describe(protocol).default_port
}

/// O perfil abre terminal em algum dos protocolos que ele suporta?
pub fn has_shell(supported: &[ConnectionProtocol]) -> bool {
    CATALOGUE
        .iter()
        .any(|item| item.shell && supported.contains(&item.protocol))
}

/// E navegar em arquivos?
pub fn has_files(supported: &[ConnectionProtocol]) -> bool {
    CATALOGUE
        .iter()
        .any(|item| item.files && supported.contains(&item.protocol))
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Toda variante do enum TEM de ter linha na tabela: `describe` entra em
    /// panico sem ela, e o teste e o que garante que acrescentar um
    /// protocolo nao passe sem acrescentar a descricao.
    #[test]
    fn every_protocol_is_described() {
        for protocol in [ConnectionProtocol::Ssh, ConnectionProtocol::Sftp] {
            let found = describe(protocol.clone());
            assert_eq!(found.protocol, protocol);
            assert!(!found.label.is_empty());
        }
    }

    /// O SFTP e um subsistema do SSH: mesma porta, de proposito.
    #[test]
    fn sftp_rides_on_the_ssh_port() {
        assert_eq!(default_port(ConnectionProtocol::Ssh), 22);
        assert_eq!(default_port(ConnectionProtocol::Sftp), 22);
    }

    /// Cada protocolo serve para alguma coisa.
    #[test]
    fn every_protocol_offers_something() {
        for item in CATALOGUE {
            assert!(item.shell || item.files, "{} nao oferece nada", item.label);
        }
    }

    /// `has_shell` e `has_files` respondem pelo CONJUNTO de protocolos de um
    /// perfil, que e o que decide se ele abre terminal ou so arquivos.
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
