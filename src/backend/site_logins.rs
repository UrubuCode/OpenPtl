//! Logins de site na fachada.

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

    /// Apaga TODOS os logins. Sem lixeira e sem desfazer.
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

    /// Apaga de vez. `None` esvazia a lixeira.
    pub fn site_trash_delete(&self, id: Option<&str>) -> Result<()> {
        self.vault()?.site_trash_delete(id)
    }

    pub fn passkeys(&self) -> Result<Vec<Passkey>> {
        self.vault()?.passkeys()
    }

    pub fn passkey_delete(&self, id: &str) -> Result<()> {
        self.vault()?.passkey_delete(id)
    }

    /// Senha nova para o formulário. Não é guardada até o usuário salvar.
    pub fn generate_password(&self) -> SecretString {
        crate::libs::password::generate()
    }

    /// Segredo novo para o formulário. Também não é guardado até salvar.
    pub fn generate_secret(&self) -> SecretString {
        crate::libs::password::generate_secret()
    }
}
