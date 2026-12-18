//! Verificação da chave de host, em memória, contra a lista do cofre.
//!
//! O arquivo `known_hosts` em claro era materializado no disco enquanto o cofre
//! estava aberto, e qualquer processo do mesmo usuário podia acrescentar uma
//! linha: a conexão então aceitava aquele host sem perguntar nada, e a captura
//! aditiva levava a linha para o cofre e para todos os aparelhos.
//!
//! Aqui não há arquivo. A decisão sai da lista decifrada, e o resultado diz ao
//! chamador o que fazer — aceitar, perguntar ao usuário, ou recusar.

use russh::keys::PublicKey;

use crate::libs::known_hosts::{known_host_token, TrustedHost};

/// O que fazer com a chave que o servidor apresentou.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostVerdict {
    /// A chave já está no cofre para este host. Segue sem perguntar.
    Trusted,
    /// Host sem nenhuma chave deste tipo. Precisa da confirmação do usuário.
    Unknown { fingerprint: String },
    /// Há chave deste tipo para este host, e é OUTRA.
    ///
    /// Não é "desconhecido": é a situação em que o OpenSSH grita. Pode ser
    /// rotação legítima da chave do servidor, e pode ser um intermediário. A
    /// interface precisa dizer qual das duas, e nunca tratar como novidade.
    Changed {
        fingerprint: String,
        known_fingerprint: String,
    },
    /// A chave está marcada como revogada no cofre.
    Revoked { fingerprint: String },
}

/// Decide o destino de uma chave de host.
///
/// `hosts` é a lista viva do cofre; `host` e `port` são o destino que o usuário
/// pediu, não o que o servidor afirma ser.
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

    // Só os registros deste host. O casamento é pelo token canônico, então
    // `[host]:porta` e a porta 22 implícita batem como o OpenSSH espera.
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

    // Mesmo host, mesmo algoritmo, chave diferente: trocou.
    if let Some(other) = for_host.iter().find(|entry| entry.key_type == key_type) {
        return HostVerdict::Changed {
            fingerprint,
            known_fingerprint: fingerprint_of_encoded(&other.key_type, &other.key),
        };
    }

    HostVerdict::Unknown { fingerprint }
}

/// Ordem de preferência de chave de host para um destino já conhecido.
///
/// Sem isto, um servidor que o cofre conhece pela ed25519 pode negociar ecdsa e
/// o usuário ver "host desconhecido" quando a chave na verdade confere. O
/// OpenSSH faz o mesmo: oferece primeiro o que já está no known_hosts.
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

/// O registro a gravar quando o usuário aceita a chave.
pub fn trusted_from(host: &str, port: u16, presented: &PublicKey) -> TrustedHost {
    TrustedHost {
        host: host.to_string(),
        port,
        key_type: presented.algorithm().to_string(),
        key: encode_key(presented),
        marker: String::new(),
    }
}

/// Base64 do blob da chave, como ele aparece numa linha de `known_hosts`.
fn encode_key(key: &PublicKey) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    STANDARD.encode(key.to_bytes().unwrap_or_default())
}

/// Impressão digital no formato que o OpenSSH mostra: `SHA256:...`.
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

    /// Chaves publicas reais e fixas. Nao sao geradas no teste porque o RNG do
    /// `ssh-key` e de outra versao do `rand_core` que a do projeto, e chave
    /// publica nao e segredo: fixa-las deixa o teste deterministico.
    const ED25519_A: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIO4d3EuslwxCa1W83k7OkxvRItjniUVhuLApZquyLkOc";
    const ED25519_B: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEVw/iUK1gjwHK/LKeLv/kqRnp4lcqUDJsMOjS0s/ph8";

    fn key(openssh: &str) -> PublicKey {
        PublicKey::from_openssh(openssh).expect("chave de teste valida")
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

    /// Host sem nenhuma chave registrada: tem de perguntar, nunca aceitar.
    #[test]
    fn an_unseen_host_must_be_confirmed() {
        match verify_host_key(&[], "novo.exemplo", 22, &key(ED25519_A)) {
            HostVerdict::Unknown { fingerprint } => {
                assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");
            }
            outro => panic!("esperava Unknown, veio {outro:?}"),
        }
    }

    /// Chave trocada NAO pode virar "host desconhecido".
    ///
    /// E a situacao em que o OpenSSH grita: pode ser rotacao legitima do
    /// servidor, pode ser um intermediario. Tratar como novidade faria a
    /// interface pedir uma confirmacao banal para o caso mais perigoso.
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

    /// A porta faz parte da identidade do host.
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

    /// Chave revogada nao e aceita, mesmo estando no cofre.
    #[test]
    fn a_revoked_key_is_refused() {
        let mut registro = trusted("srv.exemplo", 22, ED25519_A);
        registro.marker = "@revoked".to_string();

        assert!(matches!(
            verify_host_key(&[registro], "srv.exemplo", 22, &key(ED25519_A)),
            HostVerdict::Revoked { .. }
        ));
    }

    /// Chave de OUTRO host nao serve, ainda que esteja no cofre.
    #[test]
    fn a_key_from_another_host_does_not_count() {
        let hosts = vec![trusted("outro.exemplo", 22, ED25519_A)];
        assert!(matches!(
            verify_host_key(&hosts, "srv.exemplo", 22, &key(ED25519_A)),
            HostVerdict::Unknown { .. }
        ));
    }

    /// A ordem de preferencia poe primeiro o que o cofre ja conhece.
    ///
    /// Sem isso, um servidor conhecido pela ed25519 podia negociar ecdsa e o
    /// usuario via "host desconhecido" com a chave conferindo.
    #[test]
    fn preferred_types_lead_with_what_the_vault_knows() {
        let hosts = vec![trusted("srv.exemplo", 22, ED25519_A)];

        assert_eq!(
            preferred_key_types(&hosts, "srv.exemplo", 22),
            vec!["ssh-ed25519".to_string()]
        );
        assert!(preferred_key_types(&hosts, "outro.exemplo", 22).is_empty());
    }

    /// Revogada nao entra na preferencia de negociacao.
    #[test]
    fn a_revoked_type_is_not_preferred() {
        let mut registro = trusted("srv.exemplo", 22, ED25519_A);
        registro.marker = "@revoked".to_string();
        assert!(preferred_key_types(&[registro], "srv.exemplo", 22).is_empty());
    }

    /// O que vai para o cofre reproduz a chave apresentada.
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
