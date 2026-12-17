use super::*;
use crate::constants::{MUTATIONS_FILE_NAME, NOTES_FILE_NAME};
use crate::libs::mutations::MutationBatch;
use std::path::Path;
use tempfile::tempdir;

pub(super) fn test_vault_manager(storage_root: &Path) -> VaultManager {
    fs::create_dir_all(storage_root).expect("test storage should be created");
    VaultManager {
        storage_root: storage_root.to_path_buf(),
        openptl_path: storage_root.join(OPENPTL_FILE_NAME),
        profile_path: storage_root.join(PROFILE_FILE_NAME),
        manifest_path: storage_root.join(MANIFEST_FILE_NAME),
        known_hosts_path: storage_root.join("known_hosts"),
        known_hosts_bin_path: storage_root.join(KNOWN_HOSTS_FILE_NAME),
        notes_path: storage_root.join(NOTES_FILE_NAME),
        mutations_path: storage_root.join(MUTATIONS_FILE_NAME),
        runtime: VaultRuntime::default(),
    }
}

pub(super) fn snapshot_files(vault: &VaultManager) -> HashMap<String, Vec<u8>> {
    vault
        .list_local_bin_files()
        .expect("snapshot should list files")
        .into_iter()
        .collect()
}

#[test]
pub(super) fn known_hosts_round_trip_through_encrypted_store() {
    let temp_dir = tempdir().expect("temp dir should be created");
    let storage_root = temp_dir.path().join("kh-test");
    let mut vault = test_vault_manager(&storage_root);
    vault
        .init("senha-super-segura".to_string())
        .expect("vault should initialize");

    // Simulate a host learned during a session: written to the working file,
    // then captured into the encrypted store.
    let kh = "example.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5\n";
    fs::write(vault.known_hosts_path(), kh).expect("write working known_hosts");
    vault.capture_known_hosts().expect("capture should persist");

    assert!(
        storage_root.join(KNOWN_HOSTS_FILE_NAME).exists(),
        "encrypted known_hosts.bin should be written"
    );

    // Lock and unlock: the working file must be re-materialized from the store.
    vault.lock();
    fs::remove_file(vault.known_hosts_path()).ok();
    vault
        .unlock("senha-super-segura".to_string())
        .expect("vault should unlock");

    let materialized =
        fs::read_to_string(vault.known_hosts_path()).expect("working file materialized");
    assert_eq!(
        materialized, kh,
        "known_hosts survives the encrypted round-trip"
    );
}

#[test]
pub(super) fn should_keep_password_valid_for_snapshot_x_even_after_snapshot_y_changes() {
    let temp_dir = tempdir().expect("temp dir should be created");
    let storage_root = temp_dir.path().join("vault-test");
    let mut vault = test_vault_manager(&storage_root);
    let password = "senha-super-segura";

    vault
        .init(password.to_string())
        .expect("vault should initialize");

    // Versao X: estado inicial sincronizado.
    let snapshot_x = snapshot_files(&vault);
    let header_x = vault.remote_header().expect("header should be derived");

    // Versao Y: cliente altera settings e persiste.
    let mut settings = vault.settings_get().expect("settings should load");
    settings.sync_interval_minutes = 7;
    settings.sync_on_settings_change = true;
    vault
        .settings_update(settings)
        .expect("settings should be updated");

    assert_eq!(
        vault
            .settings_get()
            .expect("settings should load")
            .sync_interval_minutes,
        7,
        "a versao Y difere da X"
    );

    // Mesmo com Y local, a senha atual continua valida para o cabecalho de X.
    assert!(
        VaultManager::password_matches_header(&vault.vault_id(), &header_x, password)
            .expect("password validation should run"),
        "same password should validate against version X metadata"
    );

    // Restaurando X com a mesma senha deve continuar descriptografando normalmente.
    vault
        .replace_local_files(&snapshot_x)
        .expect("replacing with snapshot X should succeed");
    vault.lock();
    let status = vault
        .unlock(password.to_string())
        .expect("unlock with same password should succeed for snapshot X");
    assert!(!status.locked, "vault should be unlocked after restoring X");
}

/// Um segundo aparelho, com a mesma senha, nasce vazio e recebe o conteúdo
/// pelo log: nenhum arquivo do cofre trafega.
/// Um segundo aparelho DO MESMO cofre.
///
/// O diretorio folha tem o mesmo nome de proposito: o `vault_id` e o nome do
/// diretorio, e dois aparelhos do mesmo cofre compartilham esse id. Com nomes
/// diferentes o teste nao representava dois aparelhos, e sim dois cofres.
fn paired_vault(source: &VaultManager, storage: &Path, password: &str) -> VaultManager {
    let header = source.remote_header().expect("header");
    let mut other = test_vault_manager(storage);
    other
        .init_from_remote_header(password, &header)
        .expect("second device should adopt the remote header");
    other
}

fn as_remote(batches: Vec<MutationBatch>) -> Vec<(String, MutationBatch)> {
    batches
        .into_iter()
        .map(|batch| (format!("drive-{}", batch.mutation_id), batch))
        .collect()
}

#[test]
fn a_second_device_receives_connections_through_the_log() {
    let storage = tempdir().expect("temp dir");
    let password = "senha-super-segura";

    let mut first = test_vault_manager(&storage.path().join("aparelho-a").join("cofre-partilhado"));
    first.init(password.to_string()).expect("init");
    first
        .connection_save(ConnectionProfile {
            name: "producao".into(),
            host: "10.0.0.9".into(),
            port: 2222,
            username: "root".into(),
            ..Default::default()
        })
        .expect("save");

    let mut second = paired_vault(
        &first,
        &storage.path().join("aparelho-b").join("cofre-partilhado"),
        password,
    );
    assert!(second.connections_list().expect("list").is_empty());

    let batches = as_remote(
        first
            .pending_batches(&first.begin_sync().expect("sessao"))
            .expect("pending"),
    );
    assert!(!batches.is_empty(), "a alteracao local vira lote");
    second
        .ingest_remote(&second.begin_sync().expect("sessao"), &batches, Vec::new())
        .expect("ingest");

    let received = second.connections_list().expect("list");
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].host, "10.0.0.9");
    assert_eq!(received[0].port, 2222);
}

#[test]
fn edits_to_different_fields_of_the_same_host_both_survive() {
    let storage = tempdir().expect("temp dir");
    let password = "senha-super-segura";

    let mut first = test_vault_manager(&storage.path().join("aparelho-a").join("cofre-partilhado"));
    first.init(password.to_string()).expect("init");
    let host = first
        .connection_save(ConnectionProfile {
            name: "producao".into(),
            host: "10.0.0.9".into(),
            port: 22,
            username: "root".into(),
            ..Default::default()
        })
        .expect("save");

    let mut second = paired_vault(
        &first,
        &storage.path().join("aparelho-b").join("cofre-partilhado"),
        password,
    );
    second
        .ingest_remote(
            &second.begin_sync().expect("sessao"),
            &as_remote(
                first
                    .pending_batches(&first.begin_sync().expect("sessao"))
                    .expect("pending"),
            ),
            Vec::new(),
        )
        .expect("ingest");
    for batch in first
        .pending_batches(&first.begin_sync().expect("sessao"))
        .expect("pending")
    {
        first
            .confirm_pushed(
                &first.begin_sync().expect("sessao"),
                batch.mutation_id,
                &format!("drive-{}", batch.mutation_id),
            )
            .expect("confirm");
    }

    // Cada aparelho mexe num campo diferente do mesmo host, sem se ver.
    let mut from_first = host.clone();
    from_first.port = 2222;
    first.connection_save(from_first).expect("save");

    let mut from_second = second.profile_by_id(&host.id).expect("host");
    from_second.username = "deploy".into();
    second.connection_save(from_second).expect("save");

    let first_batches = as_remote(
        first
            .pending_batches(&first.begin_sync().expect("sessao"))
            .expect("pending"),
    );
    let second_batches = as_remote(
        second
            .pending_batches(&second.begin_sync().expect("sessao"))
            .expect("pending"),
    );
    first
        .ingest_remote(
            &first.begin_sync().expect("sessao"),
            &second_batches,
            Vec::new(),
        )
        .expect("ingest");
    second
        .ingest_remote(
            &second.begin_sync().expect("sessao"),
            &first_batches,
            Vec::new(),
        )
        .expect("ingest");

    for vault in [&first, &second] {
        let profile = vault.profile_by_id(&host.id).expect("host");
        assert_eq!(profile.port, 2222, "a porta do primeiro aparelho sobrevive");
        assert_eq!(
            profile.username, "deploy",
            "o usuario do segundo aparelho sobrevive"
        );
    }
}

#[test]
fn a_deleted_host_stays_deleted_on_both_devices() {
    let storage = tempdir().expect("temp dir");
    let password = "senha-super-segura";

    let mut first = test_vault_manager(&storage.path().join("aparelho-a").join("cofre-partilhado"));
    first.init(password.to_string()).expect("init");
    let host = first
        .connection_save(ConnectionProfile {
            name: "temporario".into(),
            host: "10.0.0.9".into(),
            username: "root".into(),
            ..Default::default()
        })
        .expect("save");

    let mut second = paired_vault(
        &first,
        &storage.path().join("aparelho-b").join("cofre-partilhado"),
        password,
    );
    second
        .ingest_remote(
            &second.begin_sync().expect("sessao"),
            &as_remote(
                first
                    .pending_batches(&first.begin_sync().expect("sessao"))
                    .expect("pending"),
            ),
            Vec::new(),
        )
        .expect("ingest");
    for batch in first
        .pending_batches(&first.begin_sync().expect("sessao"))
        .expect("pending")
    {
        first
            .confirm_pushed(
                &first.begin_sync().expect("sessao"),
                batch.mutation_id,
                &format!("drive-{}", batch.mutation_id),
            )
            .expect("confirm");
    }
    assert_eq!(second.connections_list().expect("list").len(), 1);

    first.connection_delete(&host.id).expect("delete");
    second
        .ingest_remote(
            &second.begin_sync().expect("sessao"),
            &as_remote(
                first
                    .pending_batches(&first.begin_sync().expect("sessao"))
                    .expect("pending"),
            ),
            Vec::new(),
        )
        .expect("ingest");

    assert!(
        second.connections_list().expect("list").is_empty(),
        "a lapide remove o host no outro aparelho"
    );
}

#[test]
fn the_same_batch_arriving_twice_changes_nothing() {
    let storage = tempdir().expect("temp dir");
    let password = "senha-super-segura";

    let mut first = test_vault_manager(&storage.path().join("aparelho-a").join("cofre-partilhado"));
    first.init(password.to_string()).expect("init");
    first
        .connection_save(ConnectionProfile {
            name: "producao".into(),
            host: "10.0.0.9".into(),
            username: "root".into(),
            ..Default::default()
        })
        .expect("save");

    let mut second = paired_vault(
        &first,
        &storage.path().join("aparelho-b").join("cofre-partilhado"),
        password,
    );
    let batches = as_remote(
        first
            .pending_batches(&first.begin_sync().expect("sessao"))
            .expect("pending"),
    );
    assert!(second
        .ingest_remote(&second.begin_sync().expect("sessao"), &batches, Vec::new())
        .expect("ingest"));

    // Um reenvio depois de a resposta se perder cria outro arquivo no Drive
    // com o mesmo lote dentro; o id da mutação é o que impede a duplicata.
    let duplicated: Vec<_> = batches
        .iter()
        .map(|(_, batch)| (format!("drive-retry-{}", batch.mutation_id), batch.clone()))
        .collect();
    assert!(
        !second
            .ingest_remote(
                &second.begin_sync().expect("sessao"),
                &duplicated,
                Vec::new()
            )
            .expect("ingest"),
        "o mesmo lote nao pode ser aplicado duas vezes"
    );
    assert_eq!(second.connections_list().expect("list").len(), 1);
}
