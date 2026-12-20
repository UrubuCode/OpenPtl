//! Installed browsers, and where each one keeps its export-passwords button.
//!
//! OpenPtl **does not read** any browser's password database. Decrypting
//! Chromium's `Login Data` with DPAPI is possible, and it is literally what a
//! credential thief does: same file, same call, same sequence.
//! Microsoft created App-Bound Encryption to prevent that, and an antivirus
//! that flagged OpenPtl for doing it would be right.
//!
//! What exists here is only the front door: opening the browser on its
//! passwords page, explaining the step by step, and waiting for the file the person
//! decided to export. The difference from the Termius reader is that Termius has
//! no export at all — when a sanctioned path exists, using the other one is
//! a choice, not a necessity.
//!
//! Passkeys do not come in: the private key is born in the TPM and does not leave it,
//! by construction. The path to move them is FIDO Alliance's CXF, which
//! Windows has not implemented yet. When it does, it will come in as one more
//! file format on this same screen.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{anyhow, Result};

/// The family decides the step by step: the Chromiums all have the same screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
}

/// A browser the program knows how to find.
pub struct Spec {
    /// Stable text. Never change one that has shipped in a release.
    pub id: &'static str,
    pub label: &'static str,
    pub family: Family,
    /// The passwords page, from the browser itself. It is our constant, and never
    /// comes from outside: it is a command-line argument to an executable.
    pub passwords_url: &'static str,
    /// Where to look, relative to the program folders and the user's.
    pub windows_paths: &'static [&'static str],
}

/// The table. Adding a browser is adding a line.
pub const CATALOGUE: &[Spec] = &[
    Spec {
        id: "edge",
        label: "Edge",
        family: Family::Chromium,
        passwords_url: "edge://wallet/passwords",
        windows_paths: &[
            "{pf86}/Microsoft/Edge/Application/msedge.exe",
            "{pf}/Microsoft/Edge/Application/msedge.exe",
        ],
    },
    Spec {
        id: "chrome",
        label: "Chrome",
        family: Family::Chromium,
        passwords_url: "chrome://password-manager/passwords",
        windows_paths: &[
            "{pf}/Google/Chrome/Application/chrome.exe",
            "{pf86}/Google/Chrome/Application/chrome.exe",
            "{local}/Google/Chrome/Application/chrome.exe",
        ],
    },
    Spec {
        id: "brave",
        label: "Brave",
        family: Family::Chromium,
        passwords_url: "brave://password-manager/passwords",
        windows_paths: &[
            "{pf}/BraveSoftware/Brave-Browser/Application/brave.exe",
            "{pf86}/BraveSoftware/Brave-Browser/Application/brave.exe",
            "{local}/BraveSoftware/Brave-Browser/Application/brave.exe",
        ],
    },
    Spec {
        id: "vivaldi",
        label: "Vivaldi",
        family: Family::Chromium,
        passwords_url: "vivaldi://settings/passwords",
        windows_paths: &[
            "{local}/Vivaldi/Application/vivaldi.exe",
            "{pf}/Vivaldi/Application/vivaldi.exe",
        ],
    },
    Spec {
        id: "opera",
        label: "Opera",
        family: Family::Chromium,
        passwords_url: "opera://settings/passwords",
        windows_paths: &["{local}/Programs/Opera/opera.exe"],
    },
    Spec {
        id: "firefox",
        label: "Firefox",
        family: Family::Firefox,
        passwords_url: "about:logins",
        windows_paths: &[
            "{pf}/Mozilla Firefox/firefox.exe",
            "{pf86}/Mozilla Firefox/firefox.exe",
        ],
    },
];

/// A browser found on disk.
#[derive(Debug, Clone)]
pub struct Found {
    pub id: String,
    pub label: String,
    pub executable: PathBuf,
    pub passwords_url: String,
    /// The path to the button, in words, for whoever is looking at the screen.
    pub steps: Vec<String>,
}

/// The ones that exist on this computer, in the table's order.
pub fn installed() -> Vec<Found> {
    CATALOGUE.iter().filter_map(locate).collect()
}

fn locate(spec: &Spec) -> Option<Found> {
    let executable = spec.windows_paths.iter().find_map(|pattern| {
        let path = PathBuf::from(expand(pattern)?);
        path.is_file().then_some(path)
    })?;

    Some(Found {
        id: spec.id.to_string(),
        label: spec.label.to_string(),
        executable,
        passwords_url: spec.passwords_url.to_string(),
        steps: steps_for(spec),
    })
}

/// Replaces `{pf}`, `{pf86}` and `{local}` with the system folders.
fn expand(pattern: &str) -> Option<String> {
    let var = |name: &str| std::env::var(name).ok();
    let replaced = pattern
        .replace("{pf86}", &var("ProgramFiles(x86)")?)
        .replace("{pf}", &var("ProgramFiles")?)
        .replace("{local}", &var("LOCALAPPDATA")?);
    Some(replaced)
}

fn steps_for(spec: &Spec) -> Vec<String> {
    let opens = || {
        crate::lang::tr_args(
            "{} opens. Paste {} in the address bar and press Enter — the address is already copied.",
            &[&spec.label, &spec.passwords_url],
        )
    };
    match spec.family {
        Family::Chromium => vec![
            opens(),
            crate::lang::tr(
                "Click the three dots next to “Saved passwords” and choose “Export passwords”.",
            ),
            crate::lang::tr(
                "Windows will ask for your identification — it is the browser itself checking that it is you.",
            ),
            crate::lang::tr("Save the .csv file wherever you like; then pick that file here."),
        ],
        Family::Firefox => vec![
            opens(),
            crate::lang::tr(
                "Click the three dots in the top right corner and choose “Export logins”.",
            ),
            crate::lang::tr("Confirm; Firefox will ask for your Windows password."),
            crate::lang::tr("Save the .csv file wherever you like; then pick that file here."),
        ],
    }
}

/// Brings the browser to the front. **Without** the address as an argument.
///
/// Chromium deliberately ignores any `chrome://`, `edge://` or
/// `brave://` passed on the command line — it is a defence of its own, so that
/// no outside program can make the browser open an internal page. Passing it
/// anyway gives no error: it opens the home page, and whoever is looking
/// thinks OpenPtl got the address wrong.
///
/// So here the browser is only opened, and the page is left to the person: the
/// address goes to the clipboard and the first step says to paste.
/// It is one step more, and it is the only path that really works.
pub fn open(id: &str) -> Result<()> {
    let found = installed()
        .into_iter()
        .find(|item| item.id == id)
        .ok_or_else(|| anyhow!("This browser is not installed here"))?;

    Command::new(&found.executable)
        .spawn()
        .map(|_| ())
        .map_err(|error| anyhow!("Could not open the browser: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ids_are_unique_and_every_one_has_a_page() {
        let mut seen = std::collections::BTreeSet::new();
        for spec in CATALOGUE {
            assert!(seen.insert(spec.id), "{} appears twice", spec.id);
            assert!(!spec.windows_paths.is_empty(), "{} has no path", spec.id);
            assert!(
                spec.passwords_url.contains("://") || spec.passwords_url.starts_with("about:"),
                "{} has a strange address",
                spec.id,
            );
        }
    }

    /// No address in the table may be http(s).
    ///
    /// They are all internal pages of the browser itself. An `https://` here
    /// would send the person to a website, which is exactly the step a phishing
    /// scam would need.
    #[test]
    fn no_page_points_to_the_web() {
        for spec in CATALOGUE {
            assert!(
                !spec.passwords_url.starts_with("http"),
                "{} points to the web",
                spec.id,
            );
        }
    }

    #[test]
    fn every_browser_explains_itself() {
        for spec in CATALOGUE {
            let steps = steps_for(spec);
            assert!(steps.len() >= 3, "{} explains too little", spec.id);
            assert!(
                steps.iter().any(|step| step.contains(".csv")),
                "{} does not say what to do with the file",
                spec.id,
            );
        }
    }

    #[test]
    fn an_unknown_browser_is_refused() {
        assert!(!CATALOGUE.iter().any(|spec| spec.id == "netscape"));
        assert!(open("netscape").is_err());
    }
}
