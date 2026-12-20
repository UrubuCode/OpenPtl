use super::tests::test_vault_manager;
use super::*;
use crate::constants::{MUTATION_BASE_SCHEMA_VERSION, SITE_LOGINS_FILE_NAME};
use crate::libs::models::{SiteLogin, SiteLoginsBinPayload, SiteMatch, SiteUri};
use crate::libs::mutations::EntityKind;
use tempfile::{tempdir, TempDir};

const PASSWORD: &str = "senha-mestra-longa";

fn open_vault() -> (TempDir, VaultManager) {
    let dir = tempdir().expect("temp dir");
    // The same folder name: both devices open the same vault.
    let mut vault = test_vault_manager(&dir.path().join("cofre"));
    vault.init(PASSWORD.into()).expect("init");
    (dir, vault)
}

fn login(site: &str) -> SiteLogin {
    SiteLogin {
        title: "Exemplo".into(),
        username: "maria".into(),
        password: "segredo-do-site".into(),
        uris: vec![SiteUri {
            uri: site.into(),
            matching: SiteMatch::BaseDomain,
        }],
        ..SiteLogin::default()
    }
}

fn note() -> Note {
    Note {
        title: "nota".into(),
        ..Note::default()
    }
}

#[test]
fn a_login_is_saved_edited_and_deleted() {
    let (_dir, mut vault) = open_vault();
    let saved = vault
        .site_login_save(login("exemplo.com/entrar?x=1"))
        .expect("create");
    assert_eq!(saved.uris[0].uri, "https://exemplo.com");

    let mut edited = vault.site_login(&saved.id).expect("read");
    edited.password = "outra".into();
    vault.site_login_save(edited).expect("edit");
    assert_eq!(vault.site_logins_list().expect("list").len(), 1);
    let read = vault.site_login(&saved.id).expect("read");
    assert_eq!(read.password.expose(), "outra");

    vault.site_login_delete(&saved.id).expect("remove");
    assert!(vault.site_logins_list().expect("list").is_empty());
    assert!(
        vault.site_login_save(saved).is_err(),
        "saving does not resurrect"
    );
}

#[test]
fn the_file_is_encrypted_survives_cleanup_and_closes_with_the_vault() {
    let (dir, mut vault) = open_vault();
    let saved = vault.site_login_save(login("exemplo.com")).expect("create");
    let path = dir.path().join("cofre").join(SITE_LOGINS_FILE_NAME);
    let raw = fs::read(&path).expect("file");
    for clear in ["segredo-do-site", "maria", "exemplo.com"] {
        let found = raw
            .windows(clear.len())
            .any(|part| part == clear.as_bytes());
        assert!(!found, "{clear} in the clear on disk");
    }

    vault.persist().expect("persist");
    assert!(path.exists(), "the cleanup must not take the file");

    vault.lock();
    assert!(vault.site_logins_list().is_err());
    assert!(vault.site_login(&saved.id).is_err());
    vault.unlock(PASSWORD.into()).expect("open");
    assert_eq!(vault.site_login(&saved.id).expect("read"), saved);
}

#[test]
fn odd_addresses_are_refused_or_reduced_to_the_origin() {
    let (_dir, mut vault) = open_vault();
    for bad in [
        "",
        "ftp://exemplo.com",
        "javascript:alert(1)",
        "https://banco.com@outro.org",
        "exemplo .com",
    ] {
        assert!(vault.site_login_save(login(bad)).is_err(), "{bad}");
    }
    for (typed, origin) in [
        (
            "HTTPS://Conta.Exemplo.com:443/",
            "https://conta.exemplo.com",
        ),
        ("http://localhost:8080/a", "http://localhost:8080"),
        ("münchen.de", "https://xn--mnchen-3ya.de"),
    ] {
        let saved = vault.site_login_save(login(typed)).expect(typed);
        assert_eq!(saved.uris[0].uri, origin);
    }
}

/// A login created here reaches the other device, and so does the removal.
#[test]
fn logins_travel_between_devices() {
    let (_a, mut first) = open_vault();
    let (_b, mut second) = open_vault();
    let saved = first.site_login_save(login("exemplo.com")).expect("create");
    assert!(deliver(&mut first, &mut second));
    assert_eq!(second.site_login(&saved.id).expect("arrived"), saved);

    first.site_login_delete(&saved.id).expect("remove");
    deliver(&mut first, &mut second);
    assert!(second.site_logins_list().expect("list").is_empty());
}

fn deliver(from: &mut VaultManager, to: &mut VaultManager) -> bool {
    let session = from.begin_sync().expect("session");
    let batches: Vec<_> = from
        .pending_batches(&session)
        .expect("batches")
        .into_iter()
        .map(|batch| (batch.mutation_id.to_string(), batch))
        .collect();
    let session = to.begin_sync().expect("session");
    to.ingest_remote(&session, &batches, Vec::new())
        .expect("receive")
}

/// Only the batch that carries a login requires a new application on the other side.
#[test]
fn only_batches_with_logins_ask_for_the_new_schema() {
    let (_dir, mut vault) = open_vault();
    vault.note_save(note()).expect("note");
    vault.site_login_save(login("exemplo.com")).expect("login");

    let session = vault.begin_sync().expect("session");
    let batches = vault.pending_batches(&session).expect("batches");
    let mut with_login = 0;
    for batch in &batches {
        let has_login = batch
            .ops
            .iter()
            .any(|op| op.entity() == EntityKind::SiteLogin);
        let is_new = batch.schema_version > MUTATION_BASE_SCHEMA_VERSION;
        assert_eq!(is_new, has_login);
        with_login += usize::from(has_login);
    }
    assert_eq!(with_login, 1);
    assert!(batches.len() > 1);
}

/// A device that has just updated: the journal already has the logins, the file does not.
#[test]
fn a_missing_file_is_rebuilt_instead_of_deleting_every_login() {
    let (dir, mut vault) = open_vault();
    let saved = vault.site_login_save(login("exemplo.com")).expect("create");
    fs::remove_file(dir.path().join("cofre").join(SITE_LOGINS_FILE_NAME)).expect("erase");

    vault.lock();
    vault.unlock(PASSWORD.into()).expect("open");
    assert_eq!(vault.site_login(&saved.id).expect("came back"), saved);

    // And the first change after that erases nothing.
    vault.note_save(note()).expect("note");
    assert_eq!(vault.site_login(&saved.id).expect("continues"), saved);
    assert_eq!(vault.notes_list().expect("notes").len(), 1);
}

/// Bytes of version 1. If this test breaks, the existing vaults do not open:
/// create another file instead of changing the struct.
#[test]
fn the_first_format_keeps_opening() {
    let uri = |uri: &str, matching| SiteUri {
        uri: uri.into(),
        matching,
    };
    let payload = SiteLoginsBinPayload {
        version: 1,
        logins: vec![SiteLogin {
            id: "a".into(),
            title: "b".into(),
            username: "c".into(),
            password: "d".into(),
            totp: "e".into(),
            notes: "f".into(),
            uris: vec![uri("g", SiteMatch::Host), uri("h", SiteMatch::Never)],
            favorite: true,
            created_at: 1,
            updated_at: 2,
        }],
    };
    let bytes = b"\x01\x01\x01a\x01b\x01c\x01d\x01e\x01f\x02\x01g\x01\x01h\x02\x01\x02\x04";
    assert_eq!(encode_bin(&payload).expect("encode"), bytes);
    let read: SiteLoginsBinPayload = decode_bin(bytes, "v1").expect("read");
    assert_eq!(read.logins, payload.logins);
}

/// The screen shows a single switch for all the addresses; editing must not
/// flatten the rules or resurrect a forbidden address.
#[test]
fn editing_keeps_the_rule_of_each_address() {
    let rules = |login: &SiteLogin| -> Vec<SiteMatch> {
        login.uris.iter().map(|item| item.matching).collect()
    };
    let uri = |host: &str, matching| SiteUri {
        uri: format!("https://{host}"),
        matching,
    };
    let saved = SiteLogin {
        uris: vec![
            uri("a.com", SiteMatch::BaseDomain),
            uri("b.com", SiteMatch::Never),
            uri("c.com", SiteMatch::Host),
        ],
        ..SiteLogin::default()
    };
    let typed = || {
        ["a.com", "b.com", "c.com", "novo.com"]
            .map(String::from)
            .to_vec()
    };
    assert!(!sites_are_exact(&saved.uris));

    let mut same = saved.clone();
    replace_sites(&mut same, typed(), false);
    let expected = [
        SiteMatch::BaseDomain,
        SiteMatch::Never,
        SiteMatch::Host,
        SiteMatch::BaseDomain,
    ];
    assert_eq!(rules(&same), expected);

    let mut exact = saved.clone();
    replace_sites(&mut exact, typed(), true);
    let expected = [
        SiteMatch::Host,
        SiteMatch::Never,
        SiteMatch::Host,
        SiteMatch::Host,
    ];
    assert_eq!(rules(&exact), expected);
}
