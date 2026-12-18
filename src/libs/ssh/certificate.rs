//! Certificado OpenSSH de usuário: a chave pública assinada por uma autoridade
//! em que o servidor confia.
//!
//! Ele já contém a chave pública, e por isso mora no lugar dela no Keychain.

use anyhow::{anyhow, Result};
use russh::keys::ssh_key::certificate::CertType;
use russh::keys::{Certificate, PrivateKey};

/// Pelo tipo, que é a primeira palavra da linha.
pub fn is_certificate(public: &str) -> bool {
    let kind = public.split_whitespace().next().unwrap_or_default();
    kind.ends_with("-cert-v01@openssh.com")
}

/// `None` se é uma chave pública comum.
pub fn read(public: &str) -> Result<Option<Certificate>> {
    if !is_certificate(public) {
        return Ok(None);
    }
    let found = Certificate::from_openssh(public.trim())
        .map_err(|_| anyhow!("O certificado está incompleto ou não é válido"))?;
    if found.cert_type() != CertType::User {
        return Err(anyhow!("Este certificado é de servidor, e não de usuário"));
    }
    Ok(Some(found))
}

/// Por que este certificado não serve agora com esta chave.
pub fn problem(certificate: &Certificate, key: &PrivateKey) -> Option<String> {
    if certificate.public_key() != key.public_key().key_data() {
        return Some("O certificado é de outra chave".into());
    }
    let now = u64::try_from(chrono::Utc::now().timestamp()).unwrap_or_default();
    if now >= certificate.valid_before() {
        return Some(format!(
            "O certificado venceu em {}",
            day(certificate.valid_before())
        ));
    }
    if now < certificate.valid_after() {
        return Some(format!(
            "O certificado só vale a partir de {}",
            day(certificate.valid_after())
        ));
    }
    None
}

/// Antes de guardar. Vencido pode: só a conexão precisa dele em dia.
pub fn check(public: &str, private: Option<&str>, passphrase: Option<&str>) -> Result<()> {
    let Some(certificate) = read(public)? else {
        return Ok(());
    };
    let private = private.ok_or_else(|| anyhow!("O certificado precisa da chave privada dele"))?;
    // Chave que não abre aqui já dá o próprio erro ao conectar.
    let Ok(key) = russh::keys::decode_secret_key(private, passphrase) else {
        return Ok(());
    };
    if certificate.public_key() != key.public_key().key_data() {
        return Err(anyhow!("O certificado é de outra chave privada"));
    }
    Ok(())
}

fn day(seconds: u64) -> String {
    let moment = i64::try_from(seconds)
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0));
    let local = moment.map(|moment| moment.with_timezone(&chrono::Local));
    local.map_or_else(String::new, |moment| {
        moment.format("%d/%m/%Y %H:%M").to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::models::SecretString;
    use crate::libs::ssh::keygen::{self, KeyAlgorithm};
    use crate::libs::ssh::test_server::{authority, TestServer, USER};
    use crate::libs::ssh::{Credential, SshSession};
    use russh::keys::ssh_key::certificate::Builder;

    const HOUR: i64 = 3600;

    /// A chave privada e o certificado dela, com a validade em horas a contar
    /// de agora.
    fn signed(from: i64, until: i64, kind: CertType) -> (String, String) {
        let label = KeyAlgorithm::from_label("ed25519").expect("algoritmo");
        let pair = keygen::generate(label, "teste", None).expect("par");
        let private = pair.private_key.expose().to_string();
        let key = russh::keys::decode_secret_key(&private, None).expect("chave");
        let now = chrono::Utc::now().timestamp();
        let at = |hours: i64| u64::try_from(now + hours * HOUR).expect("hora");
        let nonce = vec![3; 16];
        let mut builder =
            Builder::new(nonce, key.public_key(), at(from), at(until)).expect("validade");
        builder.cert_type(kind).expect("tipo");
        builder.valid_principal(USER).expect("usuário");
        let certificate = builder.sign(&authority()).expect("assinar");
        (private, certificate.to_openssh().expect("texto"))
    }

    async fn enter(private: &str, public: Option<&str>) -> Result<(), String> {
        let server = TestServer::start().await;
        let credential = Credential::PrivateKey {
            key: SecretString::from(private.to_string()),
            passphrase: None,
            public: public.map(str::to_string),
        };
        let hosts = std::slice::from_ref(&server.host_key);
        SshSession::connect("127.0.0.1", server.port, USER, credential, hosts)
            .await
            .map(drop)
            .map_err(|error| error.to_string())
    }

    #[tokio::test]
    async fn the_server_lets_in_who_brings_the_certificate() {
        let (private, certificate) = signed(-1, 1, CertType::User);
        enter(&private, Some(&certificate)).await.expect("entrar");
        // A chave sozinha não basta neste servidor.
        assert!(enter(&private, None).await.is_err());

        let (private, old) = signed(-2, -1, CertType::User);
        let error = enter(&private, Some(&old)).await.expect_err("vencido");
        assert!(error.contains("venceu em"), "{error}");
        let error = enter(&private, Some(&certificate)).await;
        assert!(error.expect_err("trocado").contains("outra chave"));
    }

    #[test]
    fn only_a_certificate_of_this_key_is_kept() {
        let (private, certificate) = signed(-2, -1, CertType::User);
        check(&certificate, Some(&private), None).expect("vencido pode ser guardado");
        check("ssh-ed25519 AAAA", None, None).expect("chave comum");
        let (other, host) = signed(-1, 1, CertType::Host);
        assert!(check(&certificate, Some(&other), None).is_err());
        assert!(check(&certificate, None, None).is_err());
        assert!(check(&host, Some(&other), None).is_err(), "de servidor");
        assert!(check(&certificate[..60], Some(&private), None).is_err());
    }
}
