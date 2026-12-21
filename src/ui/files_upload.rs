//! Sending things from this computer to a pane: the upload button and a drop
//! from Explorer share this one path.
//!
//! The rule is the one the server-to-server drop already follows: a name that
//! exists is never replaced without an answer. The check asks the SERVER, off
//! the event loop, for every item; if any name is taken the whole batch is
//! parked in `PENDING` and the pane's own bar asks (`FileDragStore.conflict-*`,
//! the same bar `files_drag` uses, never a second one). "Replace" sends the
//! batch with replacement allowed; "Cancel" sends nothing.
//!
//! Replacing a FOLDER means merging into it: same-named files are replaced and
//! nothing that was already there is deleted. The sentence says so.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use slint::ComponentHandle;

use super::files_ops::{start, Job};
use super::{AppWindow, FileDragStore};
use crate::backend::Backend;
use crate::lang;

/// What waits for the answer to "replace it?".
struct Batch {
    dir: String,
    items: Vec<PathBuf>,
}

thread_local! {
    static PENDING: RefCell<HashMap<String, Batch>> = RefCell::new(HashMap::new());
}

/// The folder a drop lands in: the folder row under the pointer, `".."` for
/// the parent row, or the pane's own folder. `None` while nothing is listed.
pub(super) fn target_dir(target: &str, pane_path: &str) -> Option<String> {
    let dir = match target {
        "" => pane_path.to_string(),
        ".." => Backend::sftp_parent(pane_path),
        folder => folder.to_string(),
    };
    if dir.is_empty() {
        return None;
    }
    Some(if dir.len() > 1 {
        dir.trim_end_matches('/').to_string()
    } else {
        dir
    })
}

/// The sentence next to the pointer while something from the computer hovers,
/// and its class (1 copy, 3 refused, 0 none).
pub(super) fn describe_hover(over: &str, target: &str, count: usize) -> (String, i32) {
    if over.is_empty() {
        return (String::new(), 0);
    }
    let pane = super::files_state::path_of(over);
    let Some(dir) = target_dir(target, &pane) else {
        return (lang::tr("This folder is not listed yet"), 3);
    };
    let name = match super::files_ops::last_segment(&dir).as_str() {
        "" => "/".to_string(),
        name => name.to_string(),
    };
    if count > 1 {
        (
            lang::tr_args("Upload {} items to {}", &[&count.to_string(), &name]),
            1,
        )
    } else {
        (lang::tr_args("Upload to {}", &[&name]), 1)
    }
}

/// Checks the names on the server and either asks or starts.
pub(super) fn begin(
    window: &AppWindow,
    backend: Arc<Backend>,
    session: &str,
    dir: String,
    items: Vec<PathBuf>,
) {
    if session.is_empty() || items.is_empty() {
        return;
    }
    let (handle, session) = (window.as_weak(), session.to_owned());
    std::thread::spawn(move || {
        // (display name, is a folder) of each name that is already taken.
        let mut taken: Vec<(String, bool)> = Vec::new();
        for item in &items {
            if let Ok(Some(name)) = backend.sftp_upload_conflict(&session, item, &dir) {
                taken.push((name, item.is_dir()));
            }
        }
        let _ = handle.upgrade_in_event_loop(move |window| {
            if taken.is_empty() {
                send(&window, backend, &session, &dir, items, false);
                return;
            }
            let (first, folder) = taken[0].clone();
            let mut shown = if folder {
                lang::tr_args("{} (the folder is merged)", &[&first])
            } else {
                first
            };
            if taken.len() > 1 {
                shown = lang::tr_args("{} and {} more", &[&shown, &(taken.len() - 1).to_string()]);
            }
            let store = window.global::<FileDragStore>();
            store.set_conflict_session(session.as_str().into());
            store.set_conflict_name(shown.into());
            PENDING.with(|map| map.borrow_mut().insert(session, Batch { dir, items }));
        });
    });
}

/// The bar was answered. `true` when it was a question of ours.
pub(super) fn answered(
    window: &AppWindow,
    backend: Arc<Backend>,
    session: &str,
    replace: bool,
) -> bool {
    let Some(batch) = PENDING.with(|map| map.borrow_mut().remove(session)) else {
        return false;
    };
    let store = window.global::<FileDragStore>();
    store.set_conflict_session(Default::default());
    store.set_conflict_name(Default::default());
    if replace {
        send(window, backend, session, &batch.dir, batch.items, true);
    }
    true
}

/// One queue row per item: a folder is one row, with one progress.
fn send(
    window: &AppWindow,
    backend: Arc<Backend>,
    session: &str,
    dir: &str,
    items: Vec<PathBuf>,
    replace: bool,
) {
    for local in items {
        let job = Job::Upload {
            local,
            dir: dir.to_string(),
            replace,
        };
        start(window, Arc::clone(&backend), session, job, PathBuf::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drop_lands_in_the_row_under_the_pointer_or_the_pane() {
        assert_eq!(target_dir("", "/srv/www/"), Some("/srv/www".into()));
        assert_eq!(
            target_dir("/srv/www/css", "/srv/www"),
            Some("/srv/www/css".into())
        );
        assert_eq!(target_dir("..", "/srv/www"), Some("/srv".into()));
        assert_eq!(target_dir("", "/"), Some("/".into()));
    }

    #[test]
    fn an_unlisted_pane_has_no_destination() {
        assert_eq!(target_dir("", ""), None);
    }
}
