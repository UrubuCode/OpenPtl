use serde_json::{json, Value};

use super::tests::{paired, Extension, PASSWORD};

const SITE: &str = "https://conta.exemplo.com";
const CHALLENGE: &str = "ZGVzYWZpbw";

fn create(extension: &mut Extension, origin: &str, verify: bool) -> Value {
    extension.ask(json!({
        "tipo": "criar_chave", "origem": origin, "dominio": "exemplo.com", "conta": "Y29udGE",
        "usuario": "maria", "desafio": CHALLENGE, "verificar": verify,
    }))
}

fn list(extension: &mut Extension, origin: &str, allowed: &[&str]) -> Value {
    extension.ask(json!({
        "tipo": "listar_chaves", "origem": origin, "dominio": "exemplo.com", "permitidas": allowed,
    }))
}

#[test]
fn a_passkey_serves_its_domain_and_no_other() {
    let (_dir, link, mut extension) = paired();
    let made = create(&mut extension, SITE, false);
    assert_eq!(made["tipo"], "chave_criada");
    let credential = made["dados"]["id"].as_str().expect("id");

    let found = list(&mut extension, "https://exemplo.com", &[]);
    assert_eq!(found["dados"]["chaves"][0]["usuario"], "maria");
    let id = found["dados"]["chaves"][0]["id"].clone();
    for (allowed, total) in [(credential, 1), ("b3V0cmE", 0)] {
        let found = list(&mut extension, SITE, &[allowed]);
        assert_eq!(
            found["dados"]["chaves"].as_array().map(Vec::len),
            Some(total)
        );
    }

    let mut sign = |origin: &str, domain: &str| {
        extension.ask(json!({
            "tipo": "usar_chave", "origem": origin, "dominio": domain, "item": id,
            "desafio": CHALLENGE, "verificar": false,
        }))
    };
    let signed = sign(SITE, "exemplo.com");
    assert_eq!(signed["tipo"], "chave_usada");
    assert_eq!(signed["dados"]["conta"], "Y29udGE");
    assert_eq!(
        sign("https://outro.org", "outro.org")["tipo"],
        "nao_encontrado"
    );
    assert_eq!(
        sign("https://outro.org", "exemplo.com")["tipo"],
        "chave_indisponivel"
    );

    let secret = &link.vault().expect("cofre").passkeys().expect("chaves")[0].secret;
    for answer in [made, signed, found] {
        assert!(!answer.to_string().contains(secret.expose()));
    }
}

#[test]
fn the_site_is_told_when_the_account_already_has_one() {
    let (_dir, link, mut extension) = paired();
    let made = create(&mut extension, SITE, false);
    let again = extension.ask(json!({
        "tipo": "criar_chave", "origem": SITE, "dominio": "exemplo.com", "conta": "Y29udGE",
        "usuario": "maria", "desafio": CHALLENGE, "verificar": false,
        "excluidas": [made["dados"]["id"]],
    }));
    assert_eq!(again["tipo"], "chave_ja_existe");
    assert_eq!(
        link.vault().expect("cofre").passkeys().expect("ler").len(),
        1
    );
}

#[test]
fn a_required_verification_needs_the_master_password_each_time() {
    let (_dir, link, mut extension) = paired();
    assert_eq!(
        create(&mut extension, SITE, true)["tipo"],
        "aguardando_verificacao"
    );
    let (label, _) = link.presence_asked().expect("pedido");
    assert!(label.contains("exemplo.com") && label.contains("maria"));

    link.presence_verify(&"senha-errada".into());
    assert_eq!(
        create(&mut extension, SITE, true)["tipo"],
        "aguardando_verificacao"
    );
    assert!(!link.presence_asked().expect("segue").1.is_empty());
    assert!(link
        .vault()
        .expect("cofre")
        .passkeys()
        .expect("ler")
        .is_empty());

    link.presence_verify(&PASSWORD.into());
    assert_eq!(create(&mut extension, SITE, true)["tipo"], "chave_criada");
    assert_eq!(
        create(&mut extension, SITE, true)["tipo"],
        "aguardando_verificacao"
    );
    link.presence_refuse();
    assert_eq!(
        create(&mut extension, SITE, true)["tipo"],
        "verificacao_recusada"
    );
    assert!(link.presence_asked().is_none());
}
