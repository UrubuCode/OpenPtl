//! Which system runs on the other side, and how to show it.
//!
//! A table, not an enum: the identity is stable text (`ubuntu`,
//! `windows-11`, `freebsd`) and everything else — label, colour, icon — comes from it.
//! An enum would be the natural path in Rust, and it is the wrong one here for three reasons:
//!
//! The local format is positional, so a stored value has to survive
//! versions that do not know the new ones. Text survives; a new variant in the middle
//! of an enum does not.
//!
//! Each protocol discovers the platform in its own way — SSH reads
//! `/etc/os-release`, RDP will read the version the server announces, SMB the
//! negotiated dialect. What they have in common is the **result**, and that is what
//! lives here.
//!
//! And adding Windows 11, Rocky or Alpine becomes one line in this
//! table plus an SVG, without touching whoever draws or whoever detects.

mod detect;
pub mod store;

pub use detect::{from_os_release, from_windows_version};

/// A known platform.
///
/// Only identity and name: the icon and the colour are the theme's decision and live in
/// `ui/theme/platform.slint`. Keeping them here too would create two places
/// for the same choice, and the second would silently grow old.
pub struct Platform {
    /// Stable text, stored on disk. Never change one that has shipped in a release.
    pub id: &'static str,
    pub label: &'static str,
}

/// The table. Adding a platform is adding a line here, and its pair
/// in `ui/theme/platform.slint`, which gives the icon and the colour. A test fails if
/// the two drift out of sync.
pub const CATALOGUE: &[Platform] = &[
    p("ubuntu", "Ubuntu"),
    p("debian", "Debian"),
    p("fedora", "Fedora"),
    p("rhel", "Red Hat"),
    p("centos", "CentOS"),
    p("rocky", "Rocky Linux"),
    p("almalinux", "AlmaLinux"),
    p("arch", "Arch Linux"),
    p("alpine", "Alpine"),
    p("opensuse", "openSUSE"),
    p("gentoo", "Gentoo"),
    p("linux", "Linux"),
    p("freebsd", "FreeBSD"),
    p("openbsd", "OpenBSD"),
    p("netbsd", "NetBSD"),
    p("macos", "macOS"),
    // Windows comes in now, even without RDP: detection over SSH already finds
    // servers with OpenSSH on Windows, and leaving the gap for later
    // would guarantee the table had to change shape when RDP arrives.
    p("windows-7", "Windows 7"),
    p("windows-8", "Windows 8"),
    p("windows-10", "Windows 10"),
    p("windows-11", "Windows 11"),
    p("windows-server", "Windows Server"),
    p("windows", "Windows"),
];

const fn p(id: &'static str, label: &'static str) -> Platform {
    Platform { id, label }
}

/// The platform of an id, if the table knows it.
pub fn find(id: &str) -> Option<&'static Platform> {
    CATALOGUE.iter().find(|platform| platform.id == id)
}

/// The name of a platform, for the interface to show.
///
/// Empty when unknown: inventing "Unknown" would fill the row with
/// a word that says nothing, and the absence already says that we have not
/// connected yet.
pub fn label_of(id: &str) -> &'static str {
    find(id).map(|platform| platform.label).unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A duplicate id would make `find` return the first one by chance.
    #[test]
    fn every_platform_has_its_own_id() {
        let mut ids: Vec<&str> = CATALOGUE.iter().map(|platform| platform.id).collect();
        ids.sort_unstable();
        let total = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), total, "ha id repetido no catalogo");
    }

    /// The fallback the detector uses when it does not recognize the system MUST
    /// exist in the table, otherwise it returns an id that draws nothing.
    #[test]
    fn the_detector_fallback_is_in_the_catalogue() {
        assert!(find("linux").is_some());
        assert!(find("windows").is_some());
    }

    /// Every SVG the theme references MUST exist: a wrong path
    /// draws nothing, and nothing is indistinguishable from "I have not detected yet".
    ///
    /// It reads the paths from the theme's own file, and not from a list here:
    /// that way the test checks what is actually used.
    #[test]
    fn every_icon_the_theme_names_exists() {
        let source = std::fs::read_to_string("ui/theme/platform.slint")
            .expect("ui/theme/platform.slint is gone");

        let mut found = 0;
        for piece in source.split("assets/icons/os/").skip(1) {
            let Some(name) = piece.split('"').next() else {
                continue;
            };
            let path = format!("assets/icons/os/{name}");
            assert!(
                std::path::Path::new(&path).exists(),
                "the theme points to {path}, which does not exist",
            );
            found += 1;
        }

        assert!(found > 0, "the theme does not reference any icon");
    }

    /// The Slint table MUST know every id from here.
    ///
    /// Diverging silently would give an empty icon for a newly
    /// added system, and empty is indistinguishable from "I have not detected yet" — the
    /// worst possible outcome, because it hides its own defect.
    #[test]
    fn the_slint_table_knows_every_platform() {
        let source = std::fs::read_to_string("ui/theme/platform.slint")
            .expect("ui/theme/platform.slint is gone");

        for platform in CATALOGUE {
            let needle = format!("\"{}\"", platform.id);
            assert!(
                source.contains(&needle),
                "{} does not appear in ui/theme/platform.slint",
                platform.id,
            );
        }
    }
}
