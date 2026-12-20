//! Finding out which system runs on the other side of an SSH session.
//!
//! This is the SSH half of `libs/platform`: here the raw text is obtained,
//! there it becomes an id. When RDP arrives, it will have its own file doing
//! the same thing with what its server announces, and nothing that draws the
//! list will need to change.

use std::time::Duration;

use crate::libs::cancel::CancelToken;
use crate::libs::platform;

use super::SshSession;

/// How long to wait for the answer.
///
/// Short on purpose: it is decorative information. If the server takes longer
/// than that to answer a `cat`, nothing is worth holding up for the sake of an
/// icon.
const LIMIT: Duration = Duration::from_secs(5);

/// The command. A single line, with three fallbacks.
///
/// `/etc/os-release` is the standard and covers practically every modern Linux.
/// `uname -s` catches the BSDs and macOS, which lack that file. And `ver`
/// answers on Windows, where OpenSSH runs on top of `cmd`.
const PROBE: &str = "cat /etc/os-release 2>/dev/null || uname -s 2>/dev/null || ver";

impl SshSession {
    /// The id of the server's platform, or empty if it could not be told.
    ///
    /// It never fails for the caller: not knowing the system is a legitimate
    /// result, and dropping a connection that works because of an icon would be
    /// disproportionate.
    pub async fn detect_platform(&self) -> String {
        let cancel = CancelToken::default();
        let Ok(output) = self.exec(PROBE, LIMIT, &cancel, |_, _| {}).await else {
            return String::new();
        };

        classify(&output.stdout.text())
    }
}

/// Translates the command's answer into an id from the table.
fn classify(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // `os-release` is the common and most specific case: try it first.
    let found = platform::from_os_release(trimmed);
    if !found.is_empty() {
        return found.to_string();
    }

    let windows = platform::from_windows_version(trimmed);
    if !windows.is_empty() {
        return windows.to_string();
    }

    // What is left is `uname -s`, which returns a single word.
    let word = trimmed
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    match word.as_str() {
        "darwin" => "macos".to_string(),
        "freebsd" => "freebsd".to_string(),
        "openbsd" => "openbsd".to_string(),
        "netbsd" => "netbsd".to_string(),
        "linux" => "linux".to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_os_release_wins_over_everything() {
        let text = "NAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"24.04\"";
        assert_eq!(classify(text), "ubuntu");
    }

    /// BSDs and macOS have no `/etc/os-release`: the fallback is `uname -s`.
    #[test]
    fn uname_covers_what_has_no_os_release() {
        assert_eq!(classify("Darwin"), "macos");
        assert_eq!(classify("FreeBSD\n"), "freebsd");
        assert_eq!(classify("OpenBSD"), "openbsd");
        assert_eq!(classify("Linux"), "linux");
    }

    /// On Windows OpenSSH runs on top of `cmd`, and what answers is `ver`.
    #[test]
    fn windows_answers_through_ver() {
        let text = "\nMicrosoft Windows [versao 10.0.22631.4317]\n";
        assert_eq!(classify(text), "windows-11");
    }

    /// Not knowing is a legitimate result, not an error.
    #[test]
    fn silence_is_not_a_platform() {
        assert_eq!(classify(""), "");
        assert_eq!(classify("   \n \n"), "");
        assert_eq!(classify("comando nao encontrado"), "");
    }
}
