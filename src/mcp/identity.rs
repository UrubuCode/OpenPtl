//! Where the bridge keeps its own key.
//!
//! The key is made once, on the first run, and read back on every one
//! after. It lives in the system keychain and not in a file beside the
//! executable, for the ordinary reason: a file there is readable by
//! anything that can list the directory, while the keychain at least asks
//! the operating system.
//!
//! **That is a lower bar than it sounds**, and it is written here so
//! nobody mistakes it for a vault: another process running as this same
//! user can ask the keychain for this entry too. What the key buys is
//! continuity — the same bridge across runs, distinguishable from a second
//! program that shows up tomorrow — and not proof of who is running it.
//! Opening a connection is confirmed in the window for exactly that
//! reason.
//!
//! The vault's master key never goes near this. `secret_store` already
//! holds the OAuth refresh token and nothing else of consequence; this is
//! the second such entry.

use anyhow::Result;

use crate::libs::app_identity::Identity;
use crate::libs::secret_store;

/// Kept apart from the vault's own service name, so that clearing one
/// never clears the other.
const SERVICE: &str = "openptl-mcp-bridge";
const ENTRY: &str = "identity";

/// The bridge's key pair, made on first use.
pub fn load_or_make() -> Result<Identity> {
    let stored = secret_store::get(SERVICE, ENTRY).ok();
    let (identity, keep) = decide(stored.as_deref());
    if keep {
        // A keychain that refuses the write is not fatal on its own: this
        // run goes on with a key the person has not approved, every route
        // answers "unknown application", and they are told. It fails
        // closed and visibly, rather than inventing an identity.
        let _ = secret_store::set(SERVICE, ENTRY, &identity.secret_hex());
    }
    Ok(identity)
}

/// What to use, and whether it has to be written back.
///
/// Separated from the keychain so it can be tested without touching the
/// real one. On a desktop `secret_store` talks to the operating system's
/// keychain and has no test mode, and a test that wrote there would leave
/// an entry behind on the machine of whoever ran it.
fn decide(stored: Option<&str>) -> (Identity, bool) {
    if let Some(stored) = stored {
        if let Ok(identity) = Identity::from_secret_hex(stored) {
            return (identity, false);
        }
        // Stored but unreadable: a truncated write, or an entry from
        // another format. Replacing it beats refusing to start, and the
        // person approves the new key once.
    }
    (Identity::fresh(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same installation must be the same bridge, or the person would
    /// have to approve it again on every run.
    #[test]
    fn a_stored_key_is_reused_and_not_rewritten() {
        let made = Identity::fresh();
        let stored = made.secret_hex();
        let (read, keep) = decide(Some(&stored));
        assert_eq!(read.public_hex(), made.public_hex());
        assert!(!keep, "it would rewrite a key that was already good");
    }

    #[test]
    fn the_first_run_makes_one_and_asks_for_it_to_be_kept() {
        let (identity, keep) = decide(None);
        assert!(keep);
        assert_eq!(
            identity.public_hex().len(),
            130,
            "an uncompressed P-256 point in hex",
        );
    }

    /// A damaged entry must not stop the bridge from starting.
    #[test]
    fn a_damaged_entry_is_replaced_instead_of_fatal() {
        let (identity, keep) = decide(Some("not a key"));
        assert!(keep, "the rubbish has to be overwritten");
        assert_eq!(identity.public_hex().len(), 130);
    }
}
