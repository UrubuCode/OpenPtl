//! OpenSSH user certificate: the public key signed by an authority the server
//! trusts.
//!
//! It already contains the public key, which is why it lives in its place in
//! the Keychain.

use anyhow::{anyhow, Result};
use russh::keys::ssh_key::certificate::CertType;
use russh::keys::{Certificate, PrivateKey};

/// By the type, which is the first word of the line.
pub fn is_certificate(public: &str) -> bool {
    let kind = public.split_whitespace().next().unwrap_or_default();
    kind.ends_with("-cert-v01@openssh.com")
}

/// `None` if it is a plain public key.
pub fn read(public: &str) -> Result<Option<Certificate>> {
    if !is_certificate(public) {
        return Ok(None);
    }
    let found = Certificate::from_openssh(public.trim())
        .map_err(|_| anyhow!("The certificate is incomplete or not valid"))?;
    if found.cert_type() != CertType::User {
        return Err(anyhow!(
            "This is a host certificate, not a user certificate"
        ));
    }
    Ok(Some(found))
}

/// Why a certificate does not work right now with a key.
///
/// It is one thing told two ways: `plain` is English for errors, and `shown`
/// is the step the person reads while connecting, so it follows the language.
pub enum Problem {
    OtherKey,
    Expired(String),
    NotYetValid(String),
}

impl Problem {
    pub fn plain(&self) -> String {
        match self {
            Self::OtherKey => "The certificate belongs to another key".to_string(),
            Self::Expired(day) => format!("The certificate expired on {day}"),
            Self::NotYetValid(day) => format!("The certificate is only valid from {day}"),
        }
    }

    pub fn shown(&self) -> String {
        use crate::lang::{tr, tr_args};
        match self {
            Self::OtherKey => tr("The certificate belongs to another key"),
            Self::Expired(day) => tr_args("The certificate expired on {}", &[day]),
            Self::NotYetValid(day) => tr_args("The certificate is only valid from {}", &[day]),
        }
    }
}

pub fn problem(certificate: &Certificate, key: &PrivateKey) -> Option<Problem> {
    if certificate.public_key() != key.public_key().key_data() {
        return Some(Problem::OtherKey);
    }
    let now = u64::try_from(chrono::Utc::now().timestamp()).unwrap_or_default();
    if now >= certificate.valid_before() {
        return Some(Problem::Expired(day(certificate.valid_before())));
    }
    if now < certificate.valid_after() {
        return Some(Problem::NotYetValid(day(certificate.valid_after())));
    }
    None
}

/// Before storing. An expired one is fine: only the connection needs it current.
pub fn check(public: &str, private: Option<&str>, passphrase: Option<&str>) -> Result<()> {
    let Some(certificate) = read(public)? else {
        return Ok(());
    };
    let private = private.ok_or_else(|| anyhow!("The certificate needs its private key"))?;
    // A key that does not open here gives its own error when connecting.
    let Ok(key) = russh::keys::decode_secret_key(private, passphrase) else {
        return Ok(());
    };
    if certificate.public_key() != key.public_key().key_data() {
        return Err(anyhow!("The certificate belongs to another private key"));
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

    /// The private key and its certificate, with the validity in hours counted
    /// from now.
    fn signed(from: i64, until: i64, kind: CertType) -> (String, String) {
        let label = KeyAlgorithm::from_label("ed25519").expect("algorithm");
        let pair = keygen::generate(label, "test", None).expect("pair");
        let private = pair.private_key.expose().to_string();
        let key = russh::keys::decode_secret_key(&private, None).expect("key");
        let now = chrono::Utc::now().timestamp();
        let at = |hours: i64| u64::try_from(now + hours * HOUR).expect("hour");
        let nonce = vec![3; 16];
        let mut builder =
            Builder::new(nonce, key.public_key(), at(from), at(until)).expect("validity");
        builder.cert_type(kind).expect("type");
        builder.valid_principal(USER).expect("user");
        let certificate = builder.sign(&authority()).expect("sign");
        (private, certificate.to_openssh().expect("text"))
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
        enter(&private, Some(&certificate)).await.expect("sign in");
        // The key alone is not enough on this server.
        assert!(enter(&private, None).await.is_err());

        let (private, old) = signed(-2, -1, CertType::User);
        let error = enter(&private, Some(&old)).await.expect_err("expired");
        assert!(error.contains("expired on"), "{error}");
        let error = enter(&private, Some(&certificate)).await;
        assert!(error.expect_err("swapped").contains("another key"));
    }

    #[test]
    fn only_a_certificate_of_this_key_is_kept() {
        let (private, certificate) = signed(-2, -1, CertType::User);
        check(&certificate, Some(&private), None).expect("an expired one can be stored");
        check("ssh-ed25519 AAAA", None, None).expect("plain key");
        let (other, host) = signed(-1, 1, CertType::Host);
        assert!(check(&certificate, Some(&other), None).is_err());
        assert!(check(&certificate, None, None).is_err());
        assert!(
            check(&host, Some(&other), None).is_err(),
            "host certificate"
        );
        assert!(check(&certificate[..60], Some(&private), None).is_err());
    }
}
