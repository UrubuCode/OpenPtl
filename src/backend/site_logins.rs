//! Logins de site na fachada.

use anyhow::Result;

use super::Backend;
use crate::libs::models::{SecretString, SiteLogin, SiteLoginSummary};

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

    pub fn site_login_delete(&self, id: &str) -> Result<()> {
        self.vault()?.site_login_delete(id)
    }

    /// Senha nova para o formulário. Não é guardada até o usuário salvar.
    pub fn generate_password(&self) -> SecretString {
        crate::libs::password::generate()
    }
}
