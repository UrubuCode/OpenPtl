//! Importing passwords from a browser, through the CSV it exports.
//!
//! OpenPtl does not open any browser's password database: the reason is in
//! `libs/browsers.rs`. Here we only read the file the person exported and
//! chose to hand over.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, Result};

use super::Backend;
use crate::libs::browsers::{self, Found};
use crate::libs::login_csv::{self, Imported, MAX_BYTES};
use crate::libs::models::{SiteLogin, SiteMatch, SiteUri};
use crate::libs::vault::normalize_site;

/// What the preview shows, with no password.
pub struct ImportPlan {
    pub rows: Vec<PlannedLogin>,
}

pub struct PlannedLogin {
    pub title: String,
    pub site: String,
    pub username: String,
    /// Already in the vault, with the same site and the same user.
    pub repeated: bool,
    /// The full login, kept for the moment of saving.
    pub login: SiteLogin,
}

/// What saving achieved.
///
/// `refused` exists because an address the vault refuses must not bring down
/// the whole batch: losing ninety imports because of one would be worse than
/// importing ninety and reporting the one left out.
pub struct ImportOutcome {
    pub added: usize,
    pub refused: usize,
}

impl ImportPlan {
    pub fn fresh(&self) -> usize {
        self.rows.iter().filter(|row| !row.repeated).count()
    }
}

impl Backend {
    pub fn browsers_installed(&self) -> Vec<Found> {
        browsers::installed()
    }

    pub fn browser_open(&self, id: &str) -> Result<()> {
        browsers::open(id)
    }

    /// Reads the file and builds the preview OFF the interface thread.
    ///
    /// Reading the CSV and comparing it with the whole vault costs in
    /// proportion to the size of both, and a browser vault holds thousands of
    /// passwords.
    pub fn browser_csv_plan_async<F>(self: &Arc<Self>, path: PathBuf, on_done: F)
    where
        F: FnOnce(Result<ImportPlan>) + Send + 'static,
    {
        let backend = Arc::clone(self);
        self.runtime
            .spawn_blocking(move || on_done(backend.browser_csv_plan(&path)));
    }

    /// Reads the file and builds the preview, writing nothing.
    pub fn browser_csv_plan(&self, path: &Path) -> Result<ImportPlan> {
        let size = fs::metadata(path)
            .map_err(|error| anyhow!("Could not read the file: {error}"))?
            .len();
        if size > MAX_BYTES {
            return Err(anyhow!("File too large to be a password CSV"));
        }

        let text = fs::read_to_string(path)
            .map_err(|error| anyhow!("Could not read the file: {error}"))?;
        let found = login_csv::parse(&text)?;

        // What is already in the vault, by (site, user). The summary carries
        // no password, which is what we want: comparing does not need it.
        let existing: Vec<(String, String)> = self
            .site_logins()?
            .into_iter()
            .flat_map(|login| {
                let user = login.username.to_lowercase();
                login
                    .uris
                    .into_iter()
                    .map(move |uri| (uri.uri.to_lowercase(), user.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();

        let rows = found
            .into_iter()
            .map(|item| plan_one(item, &existing))
            .collect();
        Ok(ImportPlan { rows })
    }

    /// Saves OFF the interface thread.
    ///
    /// Each login is an encryption plus a disk write; a thousand of them
    /// inside the Slint callback freeze the window for seconds, and the
    /// system marks the program as hung — because it is.
    /// Saves OFF the interface thread, reporting progress.
    ///
    /// `on_step(done, total)` arrives from another thread and serves only the
    /// bar: it never carries content, only numbers.
    pub fn browser_csv_import_async<P, F>(
        self: &Arc<Self>,
        plan: ImportPlan,
        on_step: P,
        on_done: F,
    ) where
        P: Fn(usize, usize) + Send + 'static,
        F: FnOnce(Result<ImportOutcome>) + Send + 'static,
    {
        let backend = Arc::clone(self);
        self.runtime
            .spawn_blocking(move || on_done(backend.browser_csv_import(&plan, on_step)));
    }

    /// Stores in one batch only what the preview showed, skipping what
    /// already exists.
    ///
    /// In a batch, not one by one, because each single write rewrites the
    /// file and takes a snapshot of the whole vault for the journal: a
    /// thousand logins were a thousand snapshots, and that is what froze it.
    ///
    /// Only adds: no existing login is changed. An importer that overwrites
    /// silently erases a password the person changed here afterwards.
    pub fn browser_csv_import(
        &self,
        plan: &ImportPlan,
        on_step: impl Fn(usize, usize),
    ) -> Result<ImportOutcome> {
        let fresh: Vec<SiteLogin> = plan
            .rows
            .iter()
            .filter(|row| !row.repeated)
            .map(|row| row.login.clone())
            .collect();

        let total = fresh.len();
        let (added, refused) = self
            .vault()?
            .site_logins_add_many(fresh, |done| on_step(done, total))?;
        Ok(ImportOutcome { added, refused })
    }
}

fn plan_one(item: Imported, existing: &[(String, String)]) -> PlannedLogin {
    // The same normalization the vault uses when saving; an address it would
    // refuse goes in as it came and fails on save, with its own reason.
    let site = normalize_site(&item.url).unwrap_or_else(|_| item.url.clone());
    let repeated = existing
        .iter()
        .any(|(uri, user)| *uri == site.to_lowercase() && *user == item.username.to_lowercase());

    PlannedLogin {
        title: item.title.clone(),
        site: site.clone(),
        username: item.username.clone(),
        repeated,
        login: SiteLogin {
            title: item.title,
            username: item.username,
            password: item.password,
            notes: item.note.into(),
            uris: vec![SiteUri {
                uri: site,
                matching: SiteMatch::default(),
            }],
            ..SiteLogin::default()
        },
    }
}
