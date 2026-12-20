//! Site logins, in `site_logins.bin`.
//!
//! The file is decrypted on every request and zeroed on leaving scope: unlike
//! the profiles, these secrets do not stay in memory while the vault
//! is open.

use super::*;
use crate::constants::SITE_LOGINS_FILE_NAME;
use crate::libs::models::{SiteLogin, SiteLoginSummary, SiteLoginsBinPayload, SiteMatch, SiteUri};
use crate::libs::mutations::{EntityKind, MutationStore};
use crate::libs::totp::Totp;

impl VaultManager {
    fn site_logins_path(&self) -> PathBuf {
        self.storage_root.join(SITE_LOGINS_FILE_NAME)
    }

    /// List by title, without secrets.
    pub fn site_logins_list(&self) -> Result<Vec<SiteLoginSummary>> {
        self.assert_unlocked()?;
        let mut logins: Vec<_> = self
            .read_site_logins_store()?
            .logins
            .iter()
            .map(|login| SiteLoginSummary {
                id: login.id.clone(),
                title: login.title.clone(),
                username: login.username.clone(),
                uris: login.uris.clone(),
                has_totp: !login.totp.is_empty(),
                favorite: login.favorite,
            })
            .collect();
        logins.sort_by_key(|login| (login.title.to_lowercase(), login.username.to_lowercase()));
        Ok(logins)
    }

    /// The whole login, with the password: only to edit or fill in.
    pub fn site_login(&self, id: &str) -> Result<SiteLogin> {
        self.assert_unlocked()?;
        self.read_site_logins_store()?
            .logins
            .into_iter()
            .find(|login| login.id == id)
            .ok_or_else(|| anyhow!("Login not found"))
    }

    pub fn site_login_save(&mut self, mut login: SiteLogin) -> Result<SiteLogin> {
        self.assert_unlocked()?;
        normalize(&mut login)?;
        let now = Utc::now().timestamp();
        login.updated_at = now;

        let mut payload = self.read_site_logins_store()?;
        if login.id.is_empty() {
            login.id = uuid::Uuid::new_v4().to_string();
            login.created_at = now;
            payload.logins.push(login.clone());
        } else {
            // An id that vanished was removed on another device: recreating it silently
            // would undo the removal.
            let existing = payload
                .logins
                .iter_mut()
                .find(|item| item.id == login.id)
                .ok_or_else(|| anyhow!("This login was removed. Create a new one."))?;
            login.created_at = existing.created_at;
            *existing = login.clone();
        }

        self.write_site_logins_store(&payload)?;
        self.capture_mutations()?;
        Ok(login)
    }

    /// Adds several logins at once.
    ///
    /// It exists because importing by calling `site_login_save` in a loop is
    /// **quadratic**: each call reads and rewrites the whole file and, worse,
    /// calls `capture_mutations`, which serializes the WHOLE vault — connections,
    /// keys, notes, hosts — to compare with the journal. A thousand logins were a thousand
    /// snapshots of the whole vault. Here it is one read, one write and one
    /// snapshot, and the time grows in a straight line.
    ///
    /// `on_step` receives how many have been prepared, so the bar moves. It
    /// never sees the content: only the number.
    ///
    /// An invalid login does not bring the batch down; it comes back in the count of
    /// refused ones. Losing ninety imports because of one would be worse.
    pub fn site_logins_add_many(
        &mut self,
        logins: Vec<SiteLogin>,
        mut on_step: impl FnMut(usize),
    ) -> Result<(usize, usize)> {
        self.assert_unlocked()?;
        let now = Utc::now().timestamp();
        let mut payload = self.read_site_logins_store()?;
        let (mut added, mut refused) = (0, 0);

        for (index, mut login) in logins.into_iter().enumerate() {
            on_step(index + 1);
            if normalize(&mut login).is_err() {
                refused += 1;
                continue;
            }
            login.id = uuid::Uuid::new_v4().to_string();
            login.created_at = now;
            login.updated_at = now;
            payload.logins.push(login);
            added += 1;
        }

        if added > 0 {
            self.write_site_logins_store(&payload)?;
            self.capture_mutations()?;
        }
        Ok((added, refused))
    }

    pub fn site_login_delete(&mut self, id: &str) -> Result<()> {
        self.assert_unlocked()?;
        let mut payload = self.read_site_logins_store()?;
        let before = payload.logins.len();
        payload.logins.retain(|login| login.id != id);
        if payload.logins.len() == before {
            return Err(anyhow!("Login not found"));
        }
        self.write_site_logins_store(&payload)?;
        self.capture_mutations()
    }

    /// Deletes all the logins, in a single batch.
    ///
    /// In a batch for the same reason as the import: one by one, each removal rewrites
    /// the file and takes a snapshot of the whole vault for the journal.
    ///
    /// It does not go through the trash. The trash exists for the wrong click on a
    /// row; this is an explicit request, with confirmation on screen, and
    /// filling the trash with everything that was meant to be deleted would only get in the way of whoever
    /// is starting the list over.
    pub fn site_logins_clear(&mut self) -> Result<usize> {
        self.assert_unlocked()?;
        let mut payload = self.read_site_logins_store()?;
        let removed = payload.logins.len();
        if removed == 0 {
            return Ok(0);
        }
        payload.logins.clear();
        self.write_site_logins_store(&payload)?;
        self.capture_mutations()?;
        Ok(removed)
    }

    /// The journal has logins, but the file was never written here.
    ///
    /// It happens when updating a device that was already receiving the state of a newer
    /// one. Without recognizing the case, the first capture would compare "no
    /// login" with the journal and delete them all, on every device.
    pub(super) fn site_logins_unwritten(&self, store: &MutationStore) -> bool {
        !self.site_logins_path().exists()
            && !store.state.live_records(EntityKind::SiteLogin).is_empty()
    }

    pub(super) fn read_site_logins_store(&self) -> Result<SiteLoginsBinPayload> {
        let path = self.site_logins_path();
        if !path.exists() {
            return Ok(SiteLoginsBinPayload {
                version: CURRENT_PAYLOAD_VERSION,
                logins: Vec::new(),
            });
        }
        let key = self.local_file_key()?;
        let encrypted: EncryptedBin = read_bin_file(&path)?;
        decrypt_bin_payload(
            &encrypted,
            &key,
            &self.aad_for(SITE_LOGINS_FILE_NAME, ""),
            SITE_LOGINS_FILE_NAME,
        )
    }

    pub(super) fn write_site_logins_store(&self, payload: &SiteLoginsBinPayload) -> Result<()> {
        self.archive_site_logins(&payload.logins)?;
        let key = self.local_file_key()?;
        let encrypted = encrypt_bin_payload(
            payload,
            &key,
            &self.aad_for(SITE_LOGINS_FILE_NAME, ""),
            Utc::now().timestamp(),
        )?;
        write_bin_file(&self.site_logins_path(), &encrypted)
    }
}

fn normalize(login: &mut SiteLogin) -> Result<()> {
    let mut uris: Vec<SiteUri> = Vec::new();
    for item in &login.uris {
        let uri = normalize_site(&item.uri)?;
        if !uris.iter().any(|known| known.uri == uri) {
            let matching = item.matching;
            uris.push(SiteUri { uri, matching });
        }
    }
    login.uris = uris;
    // A bad key shows up now, and not when logging in to the site.
    if !login.totp.is_empty() {
        Totp::parse(login.totp.expose())?;
    }
    login.username = login.username.trim().to_string();
    login.title = login.title.trim().to_string();
    if login.title.is_empty() {
        let first = login
            .uris
            .first()
            .ok_or_else(|| anyhow!("Enter a name or the site address"))?;
        login.title = first
            .uri
            .split_once("://")
            .map(|(_, host)| host.to_string())
            .unwrap_or_default();
    }
    Ok(())
}

/// There is a single switch on screen for all the addresses: it is on when
/// none applies to subdomains.
pub fn sites_are_exact(uris: &[SiteUri]) -> bool {
    let wide = |item: &SiteUri| item.matching == SiteMatch::BaseDomain;
    !uris.is_empty() && !uris.iter().any(wide)
}

/// Swaps the addresses for the typed ones, without losing each one's rule.
///
/// It only changes the rule of whoever was already there if the user touched the switch, and even
/// then "never" stays "never": the screen does not show it, so nobody asked
/// for it to be removed.
pub fn replace_sites(login: &mut SiteLogin, typed: Vec<String>, exact: bool) {
    let chosen = if exact {
        SiteMatch::Host
    } else {
        SiteMatch::BaseDomain
    };
    let untouched = sites_are_exact(&login.uris) == exact;
    let before = std::mem::take(&mut login.uris);
    login.uris = typed
        .into_iter()
        .map(|uri| {
            let known = normalize_site(&uri)
                .ok()
                .and_then(|origin| before.iter().find(|item| item.uri == origin));
            let matching = match known.map(|item| item.matching) {
                Some(rule) if untouched || rule == SiteMatch::Never => rule,
                _ => chosen,
            };
            SiteUri { uri, matching }
        })
        .collect();
}

/// Reduces what was typed to the origin: `example.com/login` becomes
/// `https://example.com`.
/// The origin of a typed address: `https://example.com`, with no path.
///
/// Public because the browser importer needs the SAME normalization
/// to know whether a login already exists. A second version of it in another
/// file would agree today and diverge at the first fix.
pub fn normalize_site(input: &str) -> Result<String> {
    let typed = input.trim();
    let invalid = || anyhow!("Invalid site address: {typed}");
    let full = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    let url = reqwest::Url::parse(&full).map_err(|_| invalid())?;
    let web = matches!(url.scheme(), "http" | "https");
    // `https://bank.com@other.org` is other.org, and fools whoever reads it.
    if !web || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(invalid());
    }
    Ok(url.origin().ascii_serialization())
}
