//! Scope ids that shipped, and what they are called now.
//!
//! # Why this is not left to `clean`
//!
//! `clean` drops an id it does not know, and `app_save` runs it on every
//! save. A rename without a map therefore fails in the worst possible way:
//! no error, no warning, and the grant comes back **empty** — the person
//! sees an application they authorized quietly stop working, with nothing
//! anywhere saying why.
//!
//! So `migrate` runs first, on read, and `clean` only ever sees names this
//! build knows.
//!
//! # One old id can become several
//!
//! The split is not a rename when the old scope reached more than one
//! ceiling. `servers.use` could run commands *and* move files, so it
//! becomes both; dropping either would take away a reach the person had
//! already agreed to, which is not a migration, it is a change of mind
//! made on their behalf.
//!
//! The ceiling never grows here. Every line below is the same reach under
//! new names, and a test holds that down.

use super::catalogue::*;

/// Old id, and the ids that together mean the same thing today.
const RENAMES: &[(&str, &[&str])] = &[
    ("sites.list", &[WEBSITES_LIST]),
    // `sites.fill` handed out the password with no second question, so it
    // carries the reveal with it.
    ("sites.fill", &[WEBSITES_FILL, WEBSITES_REVEAL]),
    ("sites.write", &[WEBSITES_WRITE]),
    ("passkeys.use", &[PASSKEYS_LIST, PASSKEYS_USE]),
    // Commands and files, which is what it already did. `connections.list`
    // comes along because the old scope could see the released servers.
    ("servers.use", &[CONNECTIONS_LIST, SSH_EXEC]),
    (
        "servers.organize",
        &[CONNECTIONS_READ, CONNECTIONS_WRITE, CONNECTIONS_IMPORT],
    ),
];

/// Rewrites the ids this build renamed. Order is kept, duplicates are not.
///
/// An id that is not in the table passes through untouched — it is either
/// current, or unknown and `clean` will deal with it.
pub fn migrate(scopes: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(scopes.len());
    let push = |id: &str, out: &mut Vec<String>| {
        if !out.iter().any(|held| held == id) {
            out.push(id.to_string());
        }
    };
    for id in scopes {
        match RENAMES.iter().find(|(old, _)| old == id) {
            Some((_, new)) => {
                for id in *new {
                    push(id, &mut out);
                }
            }
            None => push(id, &mut out),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_new_id_in_the_table_is_a_real_scope() {
        for (old, new) in RENAMES {
            for id in *new {
                assert!(
                    super::super::find(id).is_some(),
                    "{old} maps to {id}, which is not in the catalogue",
                );
            }
            // An id may stay current and still be in the table: that is a
            // scope that GAINED a sibling, like `passkeys.use` picking up
            // `passkeys.list`. What it may not do is map to a set that
            // leaves itself out, which would silently revoke it.
            if super::super::find(old).is_some() {
                assert!(
                    new.contains(old),
                    "{old} is still current but maps to a set without itself",
                );
            }
        }
    }

    /// The whole point. A rename that reaches `clean` empties the grant.
    #[test]
    fn a_renamed_grant_survives_instead_of_emptying() {
        let old = vec!["servers.use".to_string(), "sites.list".to_string()];
        let migrated = migrate(&old);
        let kept = super::super::clean(&migrated);
        assert_eq!(migrated, kept, "migration left something clean drops");
        assert!(kept.contains(&SSH_EXEC.to_string()));
        assert!(kept.contains(&WEBSITES_LIST.to_string()));
    }

    /// Running it twice must not differ from running it once: it is applied
    /// on every read, and an already-migrated file is the normal case.
    #[test]
    fn migrating_twice_is_migrating_once() {
        let old = vec!["servers.use".to_string(), "servers.organize".to_string()];
        let once = migrate(&old);
        assert_eq!(migrate(&once), once);
    }

    #[test]
    fn an_unknown_id_is_left_for_clean_to_drop() {
        let asked = vec!["sites.everything".to_string()];
        assert_eq!(migrate(&asked), asked);
        assert!(super::super::clean(&migrate(&asked)).is_empty());
    }

    /// `sites.fill` handed out passwords with no second question. If the
    /// reveal were dropped, an extension that worked yesterday would start
    /// asking the person about something they had already allowed.
    #[test]
    fn filling_keeps_the_reach_it_already_had() {
        let migrated = migrate(&["sites.fill".to_string()]);
        assert!(migrated.contains(&WEBSITES_FILL.to_string()));
        assert!(migrated.contains(&WEBSITES_REVEAL.to_string()));
    }
}
