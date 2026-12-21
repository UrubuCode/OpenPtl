//! Opening a remote file in an editor installed on the machine.
//!
//! There is no "edit directly": a local editor only knows how to open a
//! local file. The way is to download to a temporary file, open it there,
//! watch the modification time and upload again when it changes. It is what
//! every SFTP client does, and it is why closing the editor without saving
//! sends nothing.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, Result};

mod scratch;

use super::Backend;
use crate::lang;
use crate::libs::editors::{self, ExternalEditor};

pub use scratch::{finish_all, sweep_stale};
pub(super) use scratch::{purge_staged, root as scratch_root, sweep_staged, Scratch};

/// How often the temporary file is checked.
///
/// Two seconds: fast enough to feel immediate after a Ctrl+S, and slow
/// enough to cost nothing. Watching with file system events would bring in a
/// whole dependency to gain a second.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// How long the watcher survives without any change.
///
/// Eight hours. Without a ceiling, each open file would leave a thread alive
/// until the application closes, and someone who edits dozens a day would
/// accumulate dozens of them.
const WATCH_LIMIT: Duration = Duration::from_secs(8 * 60 * 60);

impl Backend {
    /// The editors installed on this machine.
    pub fn external_editors(&self) -> Vec<ExternalEditor> {
        editors::detect()
    }

    /// Downloads the file, opens it in the chosen editor and uploads it again
    /// when it changes.
    ///
    /// Returns a channel with the watcher's notices, so the interface can say
    /// what happened without having to ask.
    /// `Arc<Self>` and not `&self`: the watcher lives on its own thread and
    /// has to hold the backend while the file is open in the editor.
    pub fn edit_externally(
        self: &std::sync::Arc<Self>,
        session_id: &str,
        remote_path: &str,
        editor: &ExternalEditor,
    ) -> Result<Receiver<String>> {
        let contents = self.sftp_read_text(session_id, remote_path)?;
        let local = scratch_path(remote_path)?;

        if let Some(parent) = local.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&local, &contents)?;
        let copy = scratch::Scratch::track(local.clone())
            .ok_or_else(|| anyhow!("Could not register the temporary copy"))?;

        if let Err(error) = std::process::Command::new(&editor.command)
            .arg(&local)
            .spawn()
        {
            copy.finish();
            return Err(anyhow!(
                "{}",
                lang::tr_args("Could not open {}: {}", &[&editor.label, &error])
            ));
        }

        let (sender, receiver) = mpsc::channel();
        let facade = std::sync::Arc::clone(self);
        let session = session_id.to_string();
        let remote = remote_path.to_string();
        let name = short_name(remote_path);

        std::thread::spawn(move || {
            let report = |text: String| sender.send(text).is_ok();
            watch(&facade, &session, &remote, &name, &copy, &report);

            // The plaintext copy goes away however the watcher ended. Edits that
            // never reached the server are the exception: they are the only copy.
            if !copy.finish() {
                report(lang::tr_args(
                    "{} was not uploaded; your edits remain at {}.",
                    &[&name, &local.display()],
                ));
            }
        });

        Ok(receiver)
    }
}

/// Watches the copy and uploads it when it changes, until it is gone, the
/// window stops listening, or the limit passes.
fn watch(
    facade: &Backend,
    session: &str,
    remote: &str,
    name: &str,
    copy: &scratch::Scratch,
    report: &dyn Fn(String) -> bool,
) {
    let local = copy.path();
    let started = SystemTime::now();
    let mut last = modified_at(local);

    loop {
        std::thread::sleep(WATCH_INTERVAL);

        // The file is gone: the editor was closed and cleaned up, or
        // someone deleted it. Stopping is better than uploading an empty
        // one.
        let Some(current) = modified_at(local) else {
            report(lang::tr_args("Stopped watching {}.", &[&name]));
            return;
        };

        if Some(current) != last {
            last = Some(current);
            let message = match std::fs::read_to_string(local) {
                Ok(text) => match facade.sftp_write_text(session, remote, &text) {
                    Ok(()) => {
                        copy.mark_synced(current);
                        lang::tr_args("{} uploaded back.", &[&name])
                    }
                    Err(error) => lang::tr_args("Could not upload {}: {}", &[&name, &error]),
                },
                Err(error) => lang::tr_args("Could not read {}: {}", &[&name, &error]),
            };

            // A closed receiver means the window is gone.
            if !report(message) {
                return;
            }
        }

        if started.elapsed().unwrap_or_default() > WATCH_LIMIT {
            report(lang::tr_args(
                "Stopped watching {} due to inactivity.",
                &[&name],
            ));
            return;
        }
    }
}

/// Where the downloaded file goes.
///
/// In one folder per run, inside the system temporary directory, and with the
/// original name: the editor shows the name on the tab and picks highlighting
/// by extension, and a random name would lose both.
fn scratch_path(remote_path: &str) -> Result<PathBuf> {
    let name = remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && *name != "." && *name != "..")
        .ok_or_else(|| anyhow!("Remote path has no file name"))?;

    // The name comes from the server: sanitizing is mandatory, otherwise a
    // `..` chosen by it would write outside the temporary folder.
    let safe: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();

    Ok(std::env::temp_dir()
        .join("openptl-edit")
        .join(uuid::Uuid::new_v4().to_string())
        .join(safe))
}

fn short_name(remote_path: &str) -> String {
    remote_path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(remote_path)
        .to_string()
}

fn modified_at(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name comes from the server: a `..` chosen by it cannot escape the
    /// temporary folder.
    #[test]
    fn a_hostile_remote_name_stays_inside_the_scratch_folder() {
        let path = scratch_path("/etc/nginx.conf").unwrap();
        assert_eq!(path.file_name().unwrap(), "nginx.conf");

        let path = scratch_path("/tmp/C:mau.dll").unwrap();
        assert_eq!(path.file_name().unwrap(), "C_mau.dll");

        assert!(scratch_path("/").is_err());
        assert!(scratch_path("..").is_err());
    }

    /// Two openings of the same file do not fight over the same temporary.
    #[test]
    fn each_opening_gets_its_own_folder() {
        let first = scratch_path("/etc/hosts").unwrap();
        let second = scratch_path("/etc/hosts").unwrap();
        assert_ne!(first, second);
        assert_eq!(first.file_name(), second.file_name());
    }
}
