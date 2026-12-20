//! External editors installed on the machine.
//!
//! A remote file is not opened directly in a local editor: it is downloaded to
//! a temporary, opened there, and sent back when it changes. This module only
//! handles **which** editors exist; opening and watching is up to the caller.
//!
//! The search is through known paths and the `PATH`, never through the system
//! registry: it is the same list on all three platforms, and an editor that is not
//! in either place the user points to by hand in the settings.

use std::path::PathBuf;

/// An editor that can be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalEditor {
    /// Stable identifier, for storing the choice.
    pub id: String,
    pub label: String,
    pub command: PathBuf,
}

/// The editors we look for, in order of preference.
///
/// The tuple is (id, name on screen, executables). Several executables per editor
/// because the same program is named differently depending on the install: VS
/// Code is `code` on the PATH and `Code.exe` in its own folder.
const KNOWN: [(&str, &str, &[&str]); 6] = [
    ("vscode", "Visual Studio Code", &["code", "code-insiders"]),
    ("zed", "Zed", &["zed", "zeditor"]),
    ("sublime", "Sublime Text", &["subl", "sublime_text"]),
    ("neovim", "Neovim", &["nvim"]),
    ("notepadpp", "Notepad++", &["notepad++"]),
    ("vim", "Vim", &["vim"]),
];

/// Looks for the installed editors.
pub fn detect() -> Vec<ExternalEditor> {
    KNOWN
        .iter()
        .filter_map(|(id, label, binaries)| {
            binaries.iter().find_map(|binary| {
                which(binary).map(|command| ExternalEditor {
                    id: (*id).to_string(),
                    label: (*label).to_string(),
                    command,
                })
            })
        })
        .collect()
}

/// The path of an executable, if it exists.
///
/// Walks the `PATH` by hand instead of calling `where` or `which`: launching a
/// process per candidate, six times, every time the menu opens, would cost more
/// than reading an environment variable.
fn which(binary: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;

    for folder in std::env::split_paths(&path) {
        for candidate in candidates(binary) {
            let full = folder.join(&candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }

    None
}

/// The file names an executable may have on this platform.
fn candidates(binary: &str) -> Vec<String> {
    if cfg!(windows) {
        // On Windows the executable is rarely the bare name: VS Code installs
        // a `code.cmd`, and looking only for `code` would find nothing.
        ["exe", "cmd", "bat", "com"]
            .iter()
            .map(|ext| format!("{binary}.{ext}"))
            .chain(std::iter::once(binary.to_string()))
            .collect()
    } else {
        vec![binary.to_string()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On Windows the bare name is almost never the executable: `code` is a
    /// `code.cmd`, and looking only for the name would find nothing.
    #[test]
    fn windows_looks_for_the_script_extensions_too() {
        let found = candidates("code");
        if cfg!(windows) {
            assert!(found.contains(&"code.cmd".to_string()));
            assert!(found.contains(&"code.exe".to_string()));
            assert!(found.contains(&"code".to_string()));
        } else {
            assert_eq!(found, vec!["code".to_string()]);
        }
    }

    /// Each known editor has a unique id: the choice is stored by id.
    #[test]
    fn every_known_editor_has_its_own_id() {
        let mut ids: Vec<&str> = KNOWN.iter().map(|(id, _, _)| *id).collect();
        ids.sort_unstable();
        let total = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), total);
    }

    /// Searching must not fail or hang, even with no editor at all.
    #[test]
    fn detecting_never_panics() {
        let _ = detect();
    }
}
