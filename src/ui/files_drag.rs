//! Dropping a remote file on a folder or on another pane.
//!
//! Slint draws the square and finds what is under the pointer (see
//! `ui/state/file-drag.slint`); this decides what a release WOULD do, says so
//! before the button goes up, and does it after.
//!
//! The rule is the one every file manager uses for the same situation:
//! - inside ONE server a drop MOVES. It is a rename, so it costs nothing, and
//!   dragging back undoes it;
//! - between two servers a drop COPIES. The source is never touched, so the
//!   worst a wrong drop does is leave an extra file.
//!
//! What is refused, and said so in the sentence next to the pointer: a folder
//! copied between servers (a half-copied tree is worse than none), a folder
//! dropped inside itself, a drop that changes nothing, and a name that could
//! escape the folder. Only the one file held is dragged: the explorer has a
//! single selection.
//!
//! Everything slow runs through `files_ops::start`, the queue the upload and
//! download already use. A name that already exists is never replaced without
//! an answer: the drop is parked in `PENDING` and the pane asks.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use slint::ComponentHandle;

use super::files_ops::{start, Job};
use super::{AppWindow, FileDragStore};
use crate::backend::Backend;
use crate::lang;

/// What releasing the button would do.
#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) enum Verdict {
    /// The pointer is over no pane: nothing to say, nothing to do.
    Nothing,
    Copy(Planned),
    Move(Planned),
    /// Would change nothing: the item is already in that folder.
    NoChange,
    /// Would be wrong or impossible; the text is the reason.
    Refused(String),
}

/// A resolved drop: which item goes where.
#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) struct Planned {
    pub from_session: String,
    pub from_path: String,
    pub to_session: String,
    pub to_dir: String,
}

/// Decides what a drop does. Pure: the panes' folders come in as arguments.
///
/// `target` is the folder row under the pointer, `".."` for the parent row, or
/// empty for the pane's own folder.
pub(super) fn decide(
    from_session: &str,
    from_path: &str,
    is_dir: bool,
    over_session: &str,
    target: &str,
    pane_path: &str,
) -> Verdict {
    if over_session.is_empty() {
        return Verdict::Nothing;
    }
    if from_path.is_empty() || from_path == ".." {
        return Verdict::Refused(lang::tr("This item cannot be dragged"));
    }
    if crate::backend::drop_name(from_path).is_err() {
        return Verdict::Refused(lang::tr("This name cannot be used as a destination"));
    }

    let to_dir = match target {
        "" => pane_path.to_string(),
        ".." => Backend::sftp_parent(pane_path),
        folder => folder.to_string(),
    };
    if to_dir.is_empty() {
        return Verdict::Refused(lang::tr("This folder is not listed yet"));
    }
    let to_dir = if to_dir.len() > 1 {
        to_dir.trim_end_matches('/').to_string()
    } else {
        to_dir
    };

    let plan = Planned {
        from_session: from_session.to_string(),
        from_path: from_path.to_string(),
        to_session: over_session.to_string(),
        to_dir,
    };

    if from_session == over_session {
        if Backend::sftp_parent(from_path) == plan.to_dir {
            return Verdict::NoChange;
        }
        let inside = plan.to_dir == from_path
            || plan
                .to_dir
                .starts_with(&format!("{}/", from_path.trim_end_matches('/')));
        if is_dir && inside {
            return Verdict::Refused(lang::tr("A folder cannot go inside itself"));
        }
        Verdict::Move(plan)
    } else if is_dir {
        Verdict::Refused(lang::tr("Folders cannot be copied between servers yet"))
    } else {
        Verdict::Copy(plan)
    }
}

/// The folder's name as the sentence shows it.
fn label(dir: &str) -> String {
    match super::files_ops::last_segment(dir).as_str() {
        "" => "/".to_string(),
        name => name.to_string(),
    }
}

/// The sentence and its class (1 copy, 2 move, 3 refused, 0 none).
pub(super) fn describe(verdict: &Verdict) -> (String, i32) {
    match verdict {
        Verdict::Nothing => (String::new(), 0),
        Verdict::Copy(plan) => (lang::tr_args("Copy to {}", &[&label(&plan.to_dir)]), 1),
        Verdict::Move(plan) => (lang::tr_args("Move to {}", &[&label(&plan.to_dir)]), 2),
        Verdict::NoChange => (lang::tr("Already in this folder"), 3),
        Verdict::Refused(reason) => (reason.clone(), 3),
    }
}

/// Puts the gesture away, whatever state it was in. The single way Rust ends one:
/// the pane reloading or a session closing destroys the row that holds the
/// pointer, and a gesture nobody can finish must not stay armed.
pub(super) fn cancel(window: &AppWindow) {
    window.global::<FileDragStore>().invoke_cancel();
}

/// Called whenever the rows are republished: that rebuilds every row, so a drag
/// in progress has lost the row that was holding the pointer.
pub(super) fn cancel_if_active(window: &AppWindow) {
    if window.global::<FileDragStore>().get_active() {
        cancel(window);
    }
}

thread_local! {
    /// The drops waiting for "replace it?", by the session whose pane asked.
    static PENDING: RefCell<HashMap<String, Planned>> = RefCell::new(HashMap::new());
}

fn verdict_for(from: &str, path: &str, is_dir: bool, over: &str, folder: &str) -> Verdict {
    let pane_path = super::files_state::path_of(over);
    decide(from, path, is_dir, over, folder, &pane_path)
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    // A refresh that came in while a file was held shows when it is let go. Deferred
    // one turn: the gesture ends INSIDE the row's own callback.
    let handle = window.as_weak();
    window.global::<FileDragStore>().on_ended(move || {
        let handle = handle.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(window) = handle.upgrade() {
                super::files_state::flush_deferred(&window);
            }
        });
    });

    let handle = window.as_weak();
    window
        .global::<FileDragStore>()
        .on_hover_changed(move |from, path, is_dir, over, folder| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<FileDragStore>();
            let (text, kind) = if store.get_external() {
                super::files_upload::describe_hover(&over, &folder, super::os_drop::held_count())
            } else {
                describe(&verdict_for(&from, &path, is_dir, &over, &folder))
            };
            store.set_verdict(text.into());
            store.set_verdict_kind(kind);
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<FileDragStore>()
        .on_released(move |from, path, is_dir, over, folder| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let verdict = verdict_for(&from, &path, is_dir, &over, &folder);
            // The gesture is over whatever happens next.
            let store = window.global::<FileDragStore>();
            store.set_verdict(Default::default());
            store.set_verdict_kind(0);

            match verdict {
                Verdict::Copy(plan) | Verdict::Move(plan) => {
                    check_then_start(&window, Arc::clone(&facade), plan);
                }
                // Said in the pane where the button was released.
                Verdict::Refused(reason) => super::files_ops::report(&window, &over, reason),
                Verdict::NoChange | Verdict::Nothing => {}
            }
        });

    let handle = window.as_weak();
    window
        .global::<FileDragStore>()
        .on_conflict_answered(move |session, replace| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            if super::files_upload::answered(&window, Arc::clone(&backend), &session, replace) {
                return;
            }
            let parked = PENDING.with(|map| map.borrow_mut().remove(session.as_str()));
            set_question(&window, "", "");
            if let (Some(plan), true) = (parked, replace) {
                begin(&window, Arc::clone(&backend), plan, true);
            }
        });
}

fn set_question(window: &AppWindow, session: &str, name: &str) {
    let store = window.global::<FileDragStore>();
    store.set_conflict_session(session.into());
    store.set_conflict_name(name.into());
}

/// Asks the destination server whether the name is taken, off the event loop,
/// and either asks the person or starts.
fn check_then_start(window: &AppWindow, backend: Arc<Backend>, plan: Planned) {
    let Ok(name) = crate::backend::drop_name(&plan.from_path) else {
        return;
    };
    let target = join(&plan.to_dir, &name);
    let handle = window.as_weak();

    std::thread::spawn(move || {
        let taken = backend
            .sftp_exists(&plan.to_session, &target)
            .unwrap_or(false);
        let _ = handle.upgrade_in_event_loop(move |window| {
            if taken {
                set_question(&window, &plan.to_session, &name);
                PENDING.with(|map| map.borrow_mut().insert(plan.to_session.clone(), plan));
            } else {
                begin(&window, backend, plan, false);
            }
        });
    });
}

/// Queues the transfer in the target pane, the way an upload is queued.
fn begin(window: &AppWindow, backend: Arc<Backend>, plan: Planned, replace: bool) {
    let job = if plan.from_session == plan.to_session {
        Job::Move {
            path: plan.from_path,
            dir: plan.to_dir,
            replace,
        }
    } else {
        Job::Copy {
            from_session: plan.from_session,
            path: plan.from_path,
            dir: plan.to_dir,
            replace,
        }
    };
    start(window, backend, &plan.to_session, job, Default::default());
}

fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decided(from: &str, path: &str, dir: bool, over: &str, target: &str, pane: &str) -> Verdict {
        decide(from, path, dir, over, target, pane)
    }

    #[test]
    fn inside_one_server_a_drop_moves_and_between_two_it_copies() {
        assert!(matches!(
            decided("a", "/home/x.txt", false, "a", "/home/docs", "/home"),
            Verdict::Move(_)
        ));
        assert!(matches!(
            decided("a", "/home/x.txt", false, "b", "", "/srv"),
            Verdict::Copy(_)
        ));
    }

    #[test]
    fn the_pane_folder_is_the_default_target() {
        let Verdict::Copy(plan) = decided("a", "/home/x.txt", false, "b", "", "/srv/www/") else {
            panic!("expected a copy");
        };
        assert_eq!(plan.to_dir, "/srv/www");
    }

    #[test]
    fn dropping_where_it_already_is_changes_nothing() {
        assert_eq!(
            decided("a", "/home/x.txt", false, "a", "", "/home"),
            Verdict::NoChange
        );
        assert_eq!(
            decided("a", "/x.txt", false, "a", "", "/"),
            Verdict::NoChange
        );
    }

    #[test]
    fn a_folder_never_goes_inside_itself() {
        assert!(matches!(
            decided("a", "/home/docs", true, "a", "/home/docs/old", "/home/docs"),
            Verdict::Refused(_)
        ));
        // A sibling whose name merely starts the same is fine.
        assert!(matches!(
            decided("a", "/home/docs", true, "a", "/home/docs2", "/home"),
            Verdict::Move(_)
        ));
    }

    #[test]
    fn a_folder_is_not_copied_between_servers() {
        assert!(matches!(
            decided("a", "/home/docs", true, "b", "", "/srv"),
            Verdict::Refused(_)
        ));
    }

    #[test]
    fn the_parent_row_targets_the_parent_of_the_pane() {
        let Verdict::Move(plan) = decided(
            "a",
            "/home/dani/docs/x",
            false,
            "a",
            "..",
            "/home/dani/docs",
        ) else {
            panic!("expected a move");
        };
        assert_eq!(plan.to_dir, "/home/dani");
    }

    #[test]
    fn no_pane_no_drop_and_the_parent_row_is_not_an_item() {
        assert_eq!(decided("a", "/x", false, "", "", ""), Verdict::Nothing);
        assert!(matches!(
            decided("a", "..", false, "b", "", "/"),
            Verdict::Refused(_)
        ));
    }

    #[test]
    fn an_unlisted_pane_is_refused_rather_than_guessed() {
        assert!(matches!(
            decided("a", "/x", false, "b", "", ""),
            Verdict::Refused(_)
        ));
    }
}
