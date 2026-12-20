//! How each protocol arrives at a platform id.
//!
//! Only the translation lives here — raw text that came from the server, table id.
//! Whoever obtains that text is the protocol: SSH runs `/etc/os-release`, and RDP
//! and SMB, when they exist, will read what the server announces in the
//! handshake. Separating it this way is what allows adding a protocol without touching
//! whoever draws.

use super::find;

/// The id from the `/etc/os-release` of a Unix-like system.
///
/// Uses `ID` and, if it is unknown, `ID_LIKE` — that is what `ID_LIKE`
/// exists for. An `ID=rocky` on a version that does not yet know Rocky falls into
/// `rhel` and draws the right family icon, instead of nothing.
pub fn from_os_release(text: &str) -> &'static str {
    let id = field(text, "ID");
    if let Some(found) = id.as_deref().and_then(find) {
        return found.id;
    }

    // `ID_LIKE` brings a space-separated list, from the closest to the most
    // distant: `ID_LIKE="rhel centos fedora"`.
    if let Some(like) = field(text, "ID_LIKE") {
        for candidate in like.split_whitespace() {
            if let Some(found) = find(candidate) {
                return found.id;
            }
        }
    }

    if id.is_some() || text.contains("PRETTY_NAME") {
        // It answered, but nothing the table knows: it is still a Unix, and the
        // generic icon says more than a blank.
        return "linux";
    }

    ""
}

/// The id from the version a Windows server announces.
///
/// Serves RDP and SMB, which do not exist yet, and already OpenSSH running on
/// Windows. The version comes as `10.0.22631` or loose text with the name.
pub fn from_windows_version(text: &str) -> &'static str {
    let lower = text.to_lowercase();

    if lower.contains("server") {
        return "windows-server";
    }

    // Windows 11 identifies itself as 10.0, and only the build separates them:
    // 22000 is its first. Without this, every Windows 11 would show up as 10.
    if let Some(build) = build_number(&lower) {
        return if build >= 22000 {
            "windows-11"
        } else {
            "windows-10"
        };
    }

    for (needle, id) in [
        ("windows 11", "windows-11"),
        ("windows 10", "windows-10"),
        ("windows 8", "windows-8"),
        ("windows 7", "windows-7"),
    ] {
        if lower.contains(needle) {
            return id;
        }
    }

    if lower.contains("windows") {
        return "windows";
    }

    ""
}

/// The third number of a version `10.0.22631`.
fn build_number(text: &str) -> Option<u32> {
    let start = text.find("10.0.")?;
    text[start + 5..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<String>()
        .parse()
        .ok()
}

/// The value of an `os-release` field, without quotes.
///
/// Comparison with the name in uppercase and the value in lowercase: the file is
/// `KEY=value`, and the table ids are lowercase.
fn field(text: &str, name: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == name)
        .map(|(_, value)| {
            value
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_lowercase()
        })
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_distributions_are_recognised() {
        assert_eq!(from_os_release("ID=ubuntu\nVERSION_ID=\"24.04\""), "ubuntu");
        assert_eq!(from_os_release("ID=debian"), "debian");
        assert_eq!(from_os_release("ID=\"arch\""), "arch");
        assert_eq!(from_os_release("ID=alpine"), "alpine");
        assert_eq!(from_os_release("ID=freebsd"), "freebsd");
    }

    /// `ID_LIKE` exists exactly for the case where the table does not know the
    /// `ID`: better the icon of the right family than none.
    #[test]
    fn an_unknown_id_falls_back_to_the_family_it_declares() {
        let text = "ID=navegador-os\nID_LIKE=\"rhel centos fedora\"";
        assert_eq!(from_os_release(text), "rhel");

        let text = "ID=pop\nID_LIKE=ubuntu debian";
        assert_eq!(from_os_release(text), "ubuntu");
    }

    /// It answered something we do not recognize: it is still Linux.
    #[test]
    fn something_unknown_is_still_linux() {
        assert_eq!(from_os_release("PRETTY_NAME=\"Alguma coisa\""), "linux");
        assert_eq!(from_os_release("ID=inexistente"), "linux");
    }

    /// It answered nothing: we do not invent a platform.
    #[test]
    fn no_answer_means_no_platform() {
        assert_eq!(from_os_release(""), "");
        assert_eq!(from_os_release("   \n  "), "");
    }

    /// Windows 11 declares itself 10.0; only the build separates them.
    #[test]
    fn eleven_is_told_apart_from_ten_by_the_build() {
        assert_eq!(from_windows_version("10.0.22631"), "windows-11");
        assert_eq!(from_windows_version("10.0.22000"), "windows-11");
        assert_eq!(from_windows_version("10.0.19045"), "windows-10");
        assert_eq!(from_windows_version("Windows 11 Pro"), "windows-11");
        assert_eq!(from_windows_version("Windows 7"), "windows-7");
        assert_eq!(
            from_windows_version("Windows Server 2022"),
            "windows-server"
        );
        assert_eq!(from_windows_version("algo"), "");
    }
}
