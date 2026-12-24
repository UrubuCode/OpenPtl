//! Applications authorized on this device, in `apps.bin`.
//!
//! Outside the mutation log, on purpose: approving a program here must not
//! approve it on the other devices. The person authorized something running
//! on THIS machine, and a program with the same name over there is a
//! different program.
//!
//! Encrypted JSON rather than positional bincode, because the scope list is
//! going to grow and every new field would otherwise mean another file.

use super::*;
use crate::constants::APPS_FILE_NAME;
use crate::libs::models::{fresh_code, ENROLMENT_MINUTES};
use crate::libs::models::{App, AppsPayload};

impl VaultManager {
    pub fn apps(&self) -> Result<AppsPayload> {
        self.assert_unlocked()?;
        let path = self.apps_path();
        if !path.exists() {
            return Ok(AppsPayload {
                version: CURRENT_PAYLOAD_VERSION,
                ..AppsPayload::default()
            });
        }
        let key = self.local_file_key()?;
        let bytes =
            fs::read(&path).with_context(|| format!("Failed to read file {}", path.display()))?;
        let mut payload: AppsPayload =
            decrypt_remote_blob(&bytes, &key, &self.aad_for(APPS_FILE_NAME, ""))
                .context("Failed to decode apps.bin")?;
        // Renames are applied HERE, on the way in, and never left to
        // `clean`: `clean` cannot tell an id this build renamed from one it
        // never knew, so a rename reaching it empties the grant in silence
        // -- no error, and an application the person authorized simply
        // stops working.
        for app in &mut payload.apps {
            app.scopes = crate::permissions::migrate(&app.scopes);
            for server in &mut app.servers {
                server.scopes = crate::permissions::migrate(&server.scopes);
            }
        }
        Ok(payload)
    }

    /// Saves one application, replacing it by key.
    ///
    /// Unknown scopes are dropped and the rest is kept: they come from a
    /// newer build with a bigger catalogue, and losing the whole grant over
    /// one unknown line would be worse than losing the line.
    pub fn app_save(&mut self, mut app: App) -> Result<App> {
        self.assert_unlocked()?;
        if app.key.trim().is_empty() {
            return Err(anyhow!("An application without a key has no identity"));
        }
        app.scopes = crate::permissions::clean(&crate::permissions::migrate(&app.scopes));
        // A release is KEPT even when the grant reaches nothing over a
        // connection. It then does nothing, and the window says so.
        // Clearing it here is what a person experiences as the switch
        // they just flicked going back on its own, with no message --
        // throwing away what somebody typed is worse than storing
        // something inert.
        // The row can only ever narrow, so anything in it the grant does
        // not reach is dropped rather than kept as a promise nobody honours.
        let granted = crate::permissions::Grant {
            scopes: app.scopes.clone(),
        };
        for server in &mut app.servers {
            server.scopes = crate::permissions::clean(&crate::permissions::migrate(&server.scopes));
            server.scopes.retain(|held| granted.reaches(held));
        }

        let mut payload = self.apps()?;
        match payload.apps.iter_mut().find(|known| known.key == app.key) {
            Some(known) => {
                app.paired_at = known.paired_at;
                *known = app.clone();
            }
            None => {
                if app.paired_at == 0 {
                    app.paired_at = Utc::now().timestamp();
                }
                payload.apps.push(app.clone());
            }
        }
        self.write_apps(&payload)?;
        Ok(app)
    }

    /// Makes a code and the application entry it will enrol.
    ///
    /// The entry exists at once, with no key: the person can name it and
    /// give it permissions while the program has not run yet. The code
    /// is returned ONCE, in clear, and only its digest is written —
    /// asking for it again is making a new one.
    pub fn enrolment_open(&mut self, label: &str, kind: &str) -> Result<String> {
        self.assert_unlocked()?;
        let code = fresh_code();
        let now = Utc::now().timestamp();
        let app_key = format!(
            "{}{}",
            crate::libs::models::PENDING_PREFIX,
            &crate::libs::models::digest_of(&code)[..16],
        );

        let mut payload = self.apps()?;
        payload.pending.retain(|waiting| waiting.open_at(now));
        payload.pending.push(crate::libs::models::Enrolment {
            digest: crate::libs::models::digest_of(&code),
            app_key: app_key.clone(),
            label: label.to_string(),
            kind: kind.to_string(),
            created_at: now,
            expires_at: now + ENROLMENT_MINUTES * 60,
        });
        payload.apps.push(App {
            key: app_key,
            label: label.to_string(),
            kind: kind.to_string(),
            paired_at: now,
            ..App::default()
        });
        self.write_apps(&payload)?;
        Ok(code)
    }

    /// Spends a code: binds `key` to the entry it was made for.
    ///
    /// Single use and single direction. The entry keeps every permission
    /// the person already gave it, and only its identity changes --
    /// which is the whole point of the entry existing before the key.
    pub fn enrolment_spend(&mut self, code: &str, key: &str) -> Result<App> {
        self.assert_unlocked()?;
        if key.trim().is_empty() {
            return Err(anyhow!("A key is needed to enrol"));
        }
        let now = Utc::now().timestamp();
        let mut payload = self.apps()?;

        let at = payload
            .pending
            .iter()
            .position(|waiting| waiting.open_at(now) && waiting.matches(code))
            .ok_or_else(|| anyhow!("That code is not valid, or it has already been used"))?;
        let spent = payload.pending.remove(at);
        // Expired ones go with it: a list that only grows is a list
        // somebody eventually reads a dead code out of.
        payload.pending.retain(|waiting| waiting.open_at(now));

        let mut app = payload
            .apps
            .iter()
            .find(|app| app.key == spent.app_key)
            .cloned()
            .unwrap_or(App {
                label: spent.label.clone(),
                kind: spent.kind.clone(),
                ..App::default()
            });
        payload.apps.retain(|known| known.key != spent.app_key);

        // What the AI page had already been given, carried over to the
        // first bridge that enrols. The old entry has no key and can
        // never authenticate, so leaving it there would be a row in the
        // list that does nothing -- and losing it would make somebody
        // set up every release again after an update.
        if let Some(at) = payload
            .apps
            .iter()
            .position(|known| known.key == crate::libs::models::BUILTIN_MCP_KEY)
        {
            let carried = payload.apps.remove(at);
            for scope in carried.scopes {
                if !app.scopes.contains(&scope) {
                    app.scopes.push(scope);
                }
            }
            for server in carried.servers {
                if app.server(&server.connection_id).is_none() {
                    app.servers.push(server);
                }
            }
        }

        app.key = key.to_string();
        app.paired_at = now;
        payload.apps.retain(|known| known.key != app.key);
        payload.apps.push(app.clone());

        self.write_apps(&payload)?;
        Ok(app)
    }

    /// The codes still open, newest first. Never the codes themselves.
    pub fn enrolments_open(&self) -> Result<Vec<crate::libs::models::Enrolment>> {
        let now = Utc::now().timestamp();
        let mut open: Vec<_> = self
            .apps()?
            .pending
            .into_iter()
            .filter(|waiting| waiting.open_at(now))
            .collect();
        open.sort_by_key(|waiting| std::cmp::Reverse(waiting.created_at));
        Ok(open)
    }

    /// Forgets an application. Its key stops being recognized at once.
    pub fn app_forget(&mut self, key: &str) -> Result<()> {
        self.assert_unlocked()?;
        let mut payload = self.apps()?;
        let before = payload.apps.len();
        payload.apps.retain(|app| app.key != key);
        if payload.apps.len() == before {
            return Ok(());
        }
        self.write_apps(&payload)
    }

    fn apps_path(&self) -> PathBuf {
        self.storage_root.join(APPS_FILE_NAME)
    }

    fn write_apps(&self, payload: &AppsPayload) -> Result<()> {
        let key = self.local_file_key()?;
        let bytes = encrypt_remote_blob(payload, &key, &self.aad_for(APPS_FILE_NAME, ""))?;
        write_atomic(&self.apps_path(), &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_vault_manager;
    use super::*;
    use crate::libs::models::{App, AppServer, KIND_AI};
    use crate::permissions;
    use tempfile::{tempdir, TempDir};

    const PASSWORD: &str = "senha-mestra-longa";

    pub(super) fn open_vault() -> (TempDir, VaultManager) {
        let dir = tempdir().expect("temp dir");
        let mut vault = test_vault_manager(&dir.path().join("cofre"));
        vault.init(PASSWORD.into()).expect("init");
        (dir, vault)
    }

    fn app(key: &str) -> App {
        App {
            key: key.into(),
            label: "Cliente".into(),
            kind: KIND_AI.into(),
            scopes: vec![permissions::WEBSITES_LIST.into()],
            ..App::default()
        }
    }

    #[test]
    fn an_app_survives_a_round_trip() {
        let (_dir, mut vault) = open_vault();
        vault.app_save(app("ab12")).expect("write");
        let read = vault.apps().expect("read");
        assert_eq!(read.apps.len(), 1);
        assert_eq!(read.find("ab12").expect("find").label, "Cliente");
    }

    #[test]
    fn saving_again_replaces_and_keeps_the_pairing_date() {
        let (_dir, mut vault) = open_vault();
        let first = vault.app_save(app("ab12")).expect("write");
        let mut again = app("ab12");
        again.label = "Outro nome".into();
        again.paired_at = 0;
        let second = vault.app_save(again).expect("rewrite");

        assert_eq!(
            vault.apps().expect("read").apps.len(),
            1,
            "did not duplicate"
        );
        assert_eq!(
            second.paired_at, first.paired_at,
            "the date is the pairing's"
        );
        assert_eq!(second.label, "Outro nome");
    }

    #[test]
    fn an_unknown_scope_is_dropped_and_the_rest_stays() {
        let (_dir, mut vault) = open_vault();
        let mut asking = app("ab12");
        asking.scopes = vec!["sites.everything".into(), permissions::WEBSITES_LIST.into()];
        let saved = vault.app_save(asking).expect("write");
        assert_eq!(saved.scopes, vec![permissions::WEBSITES_LIST.to_string()]);
    }
    /// A release survives a save even when the grant reaches nothing yet.
    ///
    /// It does nothing until a scope arrives, and the window says so. The
    /// previous behaviour discarded it, which a person experiences as the
    /// switch they just flicked going back on its own with no message --
    /// and it is how a connection released on the screen never reached
    /// the AI.
    /// Saving anything else must not unregister every application.
    ///
    /// `persist` ends by deleting the item files whose record is gone,
    /// and it used to decide that from a hand-kept list of names that
    /// `apps.bin` was not on. So saving a connection -- or a keychain
    /// entry, or a setting -- emptied the application list, and every
    /// bridge stopped being recognised: a failure with no error
    /// anywhere and no visible cause from the window.
    #[test]
    fn saving_a_connection_does_not_unregister_the_applications() {
        let (_dir, mut vault) = open_vault();
        vault.app_save(app("chave-da-ponte")).expect("register");

        let profile = crate::libs::models::ConnectionProfile {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Servidor".into(),
            host: "10.0.0.9".into(),
            ..Default::default()
        };
        vault.connection_save(profile).expect("save a connection");

        assert!(
            vault.apps().expect("apps").find("chave-da-ponte").is_some(),
            "saving a connection unregistered the application"
        );
    }

    #[test]
    fn a_release_is_kept_even_with_no_scope_to_use_it() {
        let (_dir, mut vault) = open_vault();
        let mut asking = app("ab12");
        asking.scopes.clear();
        asking.servers = vec![AppServer {
            connection_id: "c1".into(),
            ask_every_command: true,
            ..AppServer::default()
        }];
        let saved = vault.app_save(asking).expect("write");
        assert_eq!(saved.servers.len(), 1, "a liberacao foi descartada");
        assert!(
            !saved.may("c1", permissions::SSH_EXEC),
            "e ainda assim inerte"
        );
    }

    /// A row may take away and must never add. Writing one that asks for
    /// more than the grant holds has to come back trimmed, not honoured.
    #[test]
    fn a_row_is_trimmed_to_what_the_grant_reaches() {
        let (_dir, mut vault) = open_vault();
        let mut asking = app("ab12");
        asking.scopes = vec![permissions::SFTP_READ.into()];
        asking.servers = vec![AppServer {
            connection_id: "c1".into(),
            scopes: vec![permissions::SSH_EXEC.into(), permissions::SFTP_READ.into()],
            ..AppServer::default()
        }];
        let saved = vault.app_save(asking).expect("write");
        assert_eq!(
            saved.servers[0].scopes,
            vec![permissions::SFTP_READ.to_string()],
        );
    }

    /// The failure this whole migration exists to prevent: an id that was
    /// renamed must not reach `clean`, which would empty the grant with no
    /// error anywhere.
    #[test]
    fn a_grant_written_under_the_old_names_survives_a_save() {
        let (_dir, mut vault) = open_vault();
        let mut asking = app("ab12");
        asking.scopes = vec!["servers.use".into(), "sites.list".into()];
        let saved = vault.app_save(asking).expect("write");
        assert!(saved.allows(permissions::SSH_EXEC), "{:?}", saved.scopes);
        assert!(saved.allows(permissions::WEBSITES_LIST));
    }

    #[test]
    fn an_app_without_a_key_is_refused() {
        let (_dir, mut vault) = open_vault();
        assert!(vault.app_save(app("   ")).is_err());
    }

    #[test]
    fn forgetting_takes_it_off_the_list() {
        let (_dir, mut vault) = open_vault();
        vault.app_save(app("ab12")).expect("write");
        vault.app_forget("ab12").expect("forget");
        assert!(vault.apps().expect("read").apps.is_empty());
        // Forgetting what does not exist is not an error.
        vault.app_forget("ab12").expect("again");
    }
}

#[cfg(test)]
mod enrolment_tests {
    use super::tests::open_vault;
    use crate::libs::models::{App, AppServer, BUILTIN_MCP_KEY};
    use crate::permissions;

    /// The ordinary path: a code is made, a key spends it, and the
    /// entry the person had already set up becomes that key's.
    #[test]
    fn a_code_binds_the_key_to_the_entry_it_was_made_for() {
        let (_dir, mut vault) = open_vault();
        let code = vault.enrolment_open("Claude", "mcp").expect("code");

        // Permissions set before the program ever ran: the point of the
        // entry existing from the moment the code is made.
        let pending = vault.apps().expect("apps").apps[0].key.clone();
        let mut ready = vault.apps().expect("apps").apps[0].clone();
        ready.scopes = vec![permissions::SSH_EXEC.into()];
        vault.app_save(ready).expect("permissions first");

        let app = vault.enrolment_spend(&code, "deadbeef").expect("spend");
        assert_eq!(app.key, "deadbeef");
        assert!(app.allows(permissions::SSH_EXEC), "perdeu a permissao");

        let after = vault.apps().expect("apps");
        assert!(after.find("deadbeef").is_some());
        assert!(after.find(&pending).is_none(), "a entrada sem chave ficou");
        assert!(after.pending.is_empty(), "o codigo nao foi queimado");
    }

    /// Single use. The second attempt is the one an attacker makes with
    /// a code read out of a configuration file.
    #[test]
    fn a_code_works_once_and_never_again() {
        let (_dir, mut vault) = open_vault();
        let code = vault.enrolment_open("Claude", "mcp").expect("code");
        vault.enrolment_spend(&code, "aaaa").expect("first");
        assert!(
            vault.enrolment_spend(&code, "bbbb").is_err(),
            "o codigo foi aceito duas vezes",
        );
    }

    #[test]
    fn a_wrong_code_is_refused() {
        let (_dir, mut vault) = open_vault();
        vault.enrolment_open("Claude", "mcp").expect("code");
        assert!(vault.enrolment_spend("NOPE-NOPE", "aaaa").is_err());
    }

    /// What the AI page had is carried to the first bridge that
    /// enrols, or an update would silently undo every release.
    #[test]
    fn the_old_grant_is_carried_to_the_first_enrolment() {
        let (_dir, mut vault) = open_vault();
        vault
            .app_save(App {
                key: BUILTIN_MCP_KEY.into(),
                kind: "mcp".into(),
                scopes: vec![permissions::SSH_EXEC.into()],
                servers: vec![AppServer {
                    connection_id: "c1".into(),
                    ..AppServer::default()
                }],
                ..App::default()
            })
            .expect("o que a pagina antiga deixou");

        let code = vault.enrolment_open("Claude", "mcp").expect("code");
        let app = vault.enrolment_spend(&code, "deadbeef").expect("spend");

        assert!(app.allows(permissions::SSH_EXEC));
        assert!(app.may("c1", permissions::SSH_EXEC), "perdeu a liberacao");
        assert!(
            vault.apps().expect("apps").find(BUILTIN_MCP_KEY).is_none(),
            "a entrada morta ficou na lista",
        );
    }
}
