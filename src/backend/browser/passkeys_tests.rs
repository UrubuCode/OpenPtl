use serde_json::{json, Value};

use super::tests::{paired, Extension, PASSWORD};

const SITE: &str = "https://conta.exemplo.com";
const CHALLENGE: &str = "ZGVzYWZpbw";

fn create(extension: &mut Extension, origin: &str, verify: bool) -> Value {
    extension.ask(json!({
        "kind": "create_passkey", "origin": origin, "domain": "exemplo.com", "account": "Y29udGE",
        "username": "maria", "challenge": CHALLENGE, "verify": verify,
    }))
}

fn list(extension: &mut Extension, origin: &str, allowed: &[&str]) -> Value {
    extension.ask(json!({
        "kind": "list_passkeys", "origin": origin, "domain": "exemplo.com", "allowed": allowed,
    }))
}

#[test]
fn a_passkey_serves_its_domain_and_no_other() {
    let (_dir, link, mut extension) = paired();
    let made = create(&mut extension, SITE, false);
    assert_eq!(made["kind"], "passkey_created");
    let credential = made["data"]["id"].as_str().expect("id");

    let found = list(&mut extension, "https://exemplo.com", &[]);
    assert_eq!(found["data"]["passkeys"][0]["username"], "maria");
    let id = found["data"]["passkeys"][0]["id"].clone();
    for (allowed, total) in [(credential, 1), ("b3V0cmE", 0)] {
        let found = list(&mut extension, SITE, &[allowed]);
        assert_eq!(
            found["data"]["passkeys"].as_array().map(Vec::len),
            Some(total)
        );
    }

    let mut sign = |origin: &str, domain: &str| {
        extension.ask(json!({
            "kind": "use_passkey", "origin": origin, "domain": domain, "item": id,
            "challenge": CHALLENGE, "verify": false,
        }))
    };
    let signed = sign(SITE, "exemplo.com");
    assert_eq!(signed["kind"], "passkey_used");
    assert_eq!(signed["data"]["account"], "Y29udGE");
    assert_eq!(sign("https://outro.org", "outro.org")["kind"], "not_found");
    assert_eq!(
        sign("https://outro.org", "exemplo.com")["kind"],
        "passkey_unavailable"
    );

    let secret = &link.vault().expect("vault").passkeys().expect("passkeys")[0].secret;
    for answer in [made, signed, found] {
        assert!(!answer.to_string().contains(secret.expose()));
    }
}

#[test]
fn the_site_is_told_when_the_account_already_has_one() {
    let (_dir, link, mut extension) = paired();
    let made = create(&mut extension, SITE, false);
    let again = extension.ask(json!({
        "kind": "create_passkey", "origin": SITE, "domain": "exemplo.com", "account": "Y29udGE",
        "username": "maria", "challenge": CHALLENGE, "verify": false,
        "excluded": [made["data"]["id"]],
    }));
    assert_eq!(again["kind"], "passkey_exists");
    assert_eq!(
        link.vault().expect("vault").passkeys().expect("read").len(),
        1
    );
}

#[test]
fn a_required_verification_needs_the_master_password_each_time() {
    let (_dir, link, mut extension) = paired();
    assert_eq!(
        create(&mut extension, SITE, true)["kind"],
        "waiting_verification"
    );
    let (label, _) = link.presence_asked().expect("request");
    assert!(label.contains("exemplo.com") && label.contains("maria"));

    link.presence_verify(&"senha-errada".into());
    assert_eq!(
        create(&mut extension, SITE, true)["kind"],
        "waiting_verification"
    );
    assert!(!link.presence_asked().expect("still asking").1.is_empty());
    assert!(link
        .vault()
        .expect("vault")
        .passkeys()
        .expect("read")
        .is_empty());

    link.presence_verify(&PASSWORD.into());
    assert_eq!(
        create(&mut extension, SITE, true)["kind"],
        "passkey_created"
    );
    assert_eq!(
        create(&mut extension, SITE, true)["kind"],
        "waiting_verification"
    );
    link.presence_refuse();
    assert_eq!(
        create(&mut extension, SITE, true)["kind"],
        "verification_refused"
    );
    assert!(link.presence_asked().is_none());
}
