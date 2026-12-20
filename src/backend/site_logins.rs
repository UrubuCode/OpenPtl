//! Site logins on the facade.

use anyhow::Result;

use super::Backend;
use crate::libs::models::{Passkey, SecretString, SiteLogin, SiteLoginSummary};
use crate::libs::vault::{OldPassword, TrashedLogin};

impl Backend {
    pub fn site_logins(&self) -> Result<Vec<SiteLoginSummary>> {
        self.vault()?.site_logins_list()
    }

    pub fn site_login(&self, id: &str) -> Result<SiteLogin> {
        self.vault()?.site_login(id)
    }

    pub fn site_login_save(&self, login: SiteLogin) -> Result<SiteLogin> {
        self.vault()?.site_login_save(login)
    }

    /// Deletes ALL logins. No trash and no undo.
    pub fn site_logins_clear(&self) -> Result<usize> {
        self.vault()?.site_logins_clear()
    }

    pub fn site_login_delete(&self, id: &str) -> Result<()> {
        self.vault()?.site_login_delete(id)
    }

    pub fn site_login_history(&self, id: &str) -> Result<Vec<OldPassword>> {
        self.vault()?.site_login_history(id)
    }

    pub fn site_trash(&self) -> Result<Vec<TrashedLogin>> {
        self.vault()?.site_trash()
    }

    pub fn site_trash_restore(&self, id: &str) -> Result<()> {
        self.vault()?.site_trash_restore(id)
    }

    /// Deletes for good. `None` empties the trash.
    pub fn site_trash_delete(&self, id: Option<&str>) -> Result<()> {
        self.vault()?.site_trash_delete(id)
    }

    pub fn passkeys(&self) -> Result<Vec<Passkey>> {
        self.vault()?.passkeys()
    }

    pub fn passkey_delete(&self, id: &str) -> Result<()> {
        self.vault()?.passkey_delete(id)
    }

    /// New password for the form. It is not stored until the user saves.
    pub fn generate_password(&self) -> SecretString {
        crate::libs::password::generate()
    }

    /// New secret for the form. Also not stored until saved.
    pub fn generate_secret(&self) -> SecretString {
        crate::libs::password::generate_secret()
    }
}
