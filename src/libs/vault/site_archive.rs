//! Previous passwords and trash of the site logins, in `site_archive.bin`.
//!
//! It stays only on this device, and does not need to sync: the file is fed by
//! comparing the list from before with the one from after on every write, whether the change
//! comes from here or from another device. Each one keeps what it saw change.

use super::*;
use crate::constants::SITE_ARCHIVE_FILE_NAME;
use crate::libs::models::SiteLogin;

/// Previous passwords kept per login.
const MAX_PASSWORDS: usize = 10;
const TRASH_SECONDS: i64 = 30 * 24 * 60 * 60;

// The on-disk format is positional: a new field goes into another file.

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OldPassword {
    pub login_id: String,
    pub password: SecretString,
    pub changed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrashedLogin {
    pub login: SiteLogin,
    pub deleted_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct Archive {
    version: u32,
    /// The most recent first.
    passwords: Vec<OldPassword>,
    trash: Vec<TrashedLogin>,
}

impl Archive {
    /// Keeps what swapping `before` for `after` would lose.
    fn absorb(&mut self, before: &[SiteLogin], after: &[SiteLogin], now: i64) {
        for old in before {
            match after.iter().find(|login| login.id == old.id) {
                Some(new) if new.password == old.password || old.password.is_empty() => {}
                Some(_) => self.push_password(old, now),
                None => {
                    self.trash.retain(|item| item.login.id != old.id);
                    self.trash.push(TrashedLogin {
                        login: old.clone(),
                        deleted_at: now,
                    });
                }
            }
        }
        // It came back through another device: it is no longer in the trash.
        self.trash
            .retain(|item| !after.iter().any(|login| login.id == item.login.id));
        self.trash
            .retain(|item| now - item.deleted_at < TRASH_SECONDS);
        let trash = &self.trash;
        self.passwords.retain(|item| {
            let alive = after.iter().any(|login| login.id == item.login_id);
            alive || trash.iter().any(|kept| kept.login.id == item.login_id)
        });
    }

    fn push_password(&mut self, old: &SiteLogin, now: i64) {
        self.passwords.insert(
            0,
            OldPassword {
                login_id: old.id.clone(),
                password: old.password.clone(),
                changed_at: now,
            },
        );
        let mut kept = 0;
        self.passwords.retain(|item| {
            kept += usize::from(item.login_id == old.id);
            item.login_id != old.id || kept <= MAX_PASSWORDS
        });
    }
}

impl VaultManager {
    /// Called before every write of the login list.
    pub(super) fn archive_site_logins(&self, after: &[SiteLogin]) -> Result<()> {
        let before = self.read_site_logins_store()?.logins;
        let mut archive = self.read_site_archive()?;
        archive.absorb(&before, after, Utc::now().timestamp());
        self.write_site_archive(&archive)
    }

    /// Previous passwords of the login, from the most recent to the oldest.
    pub fn site_login_history(&self, id: &str) -> Result<Vec<OldPassword>> {
        let mut passwords = self.read_site_archive()?.passwords;
        passwords.retain(|item| item.login_id == id);
        Ok(passwords)
    }

    /// Trash, from the last deleted to the oldest.
    pub fn site_trash(&self) -> Result<Vec<TrashedLogin>> {
        let mut trash = self.read_site_archive()?.trash;
        let now = Utc::now().timestamp();
        trash.retain(|item| now - item.deleted_at < TRASH_SECONDS);
        trash.sort_by_key(|item| std::cmp::Reverse(item.deleted_at));
        Ok(trash)
    }

    pub fn site_trash_restore(&mut self, id: &str) -> Result<()> {
        let found = self.site_trash()?.into_iter().find(|t| t.login.id == id);
        let login = found
            .ok_or_else(|| anyhow!("This login is no longer in the trash"))?
            .login;
        let mut payload = self.read_site_logins_store()?;
        payload.logins.push(login);
        // Saving it back already takes it out of the trash.
        self.write_site_logins_store(&payload)?;
        self.capture_mutations()
    }

    /// Deletes for good. `None` empties the trash.
    pub fn site_trash_delete(&mut self, id: Option<&str>) -> Result<()> {
        let mut archive = self.read_site_archive()?;
        archive
            .trash
            .retain(|item| id.is_some_and(|id| item.login.id != id));
        let logins = self.read_site_logins_store()?.logins;
        archive.absorb(&logins, &logins, Utc::now().timestamp());
        self.write_site_archive(&archive)
    }

    fn site_archive_path(&self) -> PathBuf {
        self.storage_root.join(SITE_ARCHIVE_FILE_NAME)
    }

    fn read_site_archive(&self) -> Result<Archive> {
        self.assert_unlocked()?;
        let path = self.site_archive_path();
        if !path.exists() {
            return Ok(Archive {
                version: CURRENT_PAYLOAD_VERSION,
                ..Archive::default()
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(SITE_ARCHIVE_FILE_NAME, ""),
            SITE_ARCHIVE_FILE_NAME,
        )
    }

    fn write_site_archive(&self, archive: &Archive) -> Result<()> {
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            archive,
            &key,
            &self.aad_for(SITE_ARCHIVE_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.site_archive_path(), &encrypted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use tempfile::{tempdir, TempDir};

    fn open_vault() -> (TempDir, VaultManager) {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init("senha-mestra-longa".into()).expect("init");
        (dir, vault)
    }

    fn create(vault: &mut VaultManager, password: &str) -> SiteLogin {
        let login = SiteLogin {
            title: "Exemplo".into(),
            password: password.into(),
            ..SiteLogin::default()
        };
        vault.site_login_save(login).expect("create")
    }

    fn texts(vault: &VaultManager, id: &str) -> Vec<String> {
        let history = vault.site_login_history(id).expect("history");
        let text = |item: &OldPassword| item.password.expose().to_string();
        history.iter().map(text).collect()
    }

    #[test]
    fn changing_the_password_keeps_the_last_ones() {
        let (_dir, mut vault) = open_vault();
        let mut login = create(&mut vault, "senha-0");
        login.title = "Outro nome".into();
        vault.site_login_save(login.clone()).expect("only the name");
        assert!(texts(&vault, &login.id).is_empty());

        for n in 1..=12 {
            login.password = format!("senha-{n}").into();
            vault.site_login_save(login.clone()).expect("swap");
        }
        let kept = texts(&vault, &login.id);
        assert_eq!(kept.len(), MAX_PASSWORDS);
        assert_eq!(
            (kept[0].as_str(), kept[9].as_str()),
            ("senha-11", "senha-2")
        );
    }

    #[test]
    fn a_deleted_login_comes_back_whole() {
        let (_dir, mut vault) = open_vault();
        let mut login = create(&mut vault, "antiga");
        login.password = "nova".into();
        login = vault.site_login_save(login).expect("swap");
        vault.site_login_delete(&login.id).expect("delete");
        vault.persist().expect("the cleanup does not take the file");
        assert_eq!(vault.site_trash().expect("trash").len(), 1);

        vault.site_trash_restore(&login.id).expect("restore");
        assert!(vault.site_trash().expect("trash").is_empty());
        assert_eq!(vault.site_login(&login.id).expect("came back"), login);
        assert_eq!(texts(&vault, &login.id), ["antiga"]);

        // And the return holds on the other devices: the journal does not consider it removed.
        let store = vault.read_mutation_store().expect("journal");
        vault.materialize_from_store(&store).expect("materialize");
        assert!(vault.site_login(&login.id).is_ok());
    }

    #[test]
    fn emptying_the_trash_erases_the_old_passwords_too() {
        let (_dir, mut vault) = open_vault();
        let mut login = create(&mut vault, "antiga");
        login.password = "nova".into();
        vault.site_login_save(login.clone()).expect("swap");
        vault.site_login_delete(&login.id).expect("delete");
        vault.site_trash_delete(None).expect("empty");
        assert!(vault.site_trash().expect("trash").is_empty());
        assert!(texts(&vault, &login.id).is_empty());
        assert!(vault.site_trash_restore(&login.id).is_err());
    }

    #[test]
    fn the_trash_expires_after_thirty_days() {
        let login = |id: &str| SiteLogin {
            id: id.into(),
            ..SiteLogin::default()
        };
        let mut archive = Archive::default();
        archive.absorb(&[login("a")], &[], 1000);
        archive.absorb(&[login("b")], &[], 1000 + TRASH_SECONDS - 1);
        assert_eq!(archive.trash.len(), 2);
        archive.absorb(&[], &[], 1000 + TRASH_SECONDS);
        assert_eq!(archive.trash[0].login.id, "b");
        assert_eq!(archive.trash.len(), 1);
    }
}
