//! What Tab writes: what the file already uses.
//!
//! A Makefile recipe needs a real tab and a YAML file must never have one, so a
//! Tab key that always writes spaces silently breaks one of them: the person
//! typed a Tab and the file got something else. The style comes from the file
//! when it shows one, from its name when it does not, and is never stored.

/// How one level of indentation is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Indent {
    /// A tab character.
    Tabs,
    /// This many spaces.
    Spaces(u16),
}

/// Lines looked at. A file's style shows in its first lines, and a generated
/// file of a hundred thousand lines is not worth reading to the end for it.
const SAMPLE_LINES: usize = 2000;

/// The width used when nothing says otherwise.
const DEFAULT_WIDTH: u16 = 4;

/// The indentation `contents` (a file named `path`) uses.
pub fn detect(path: &str, contents: &str) -> Indent {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);

    // A recipe line of a Makefile IS a tab: the syntax decides, not the habit of
    // the lines around it.
    if matches!(name.as_str(), "makefile" | "gnumakefile") || extension == Some("mk") {
        return Indent::Tabs;
    }

    let (mut tabbed, mut spaced) = (0usize, 0usize);
    // The shallowest run of spaces that starts a line.
    let mut shallowest: Option<usize> = None;
    for line in contents.lines().take(SAMPLE_LINES) {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with('\t') {
            tabbed += 1;
        } else if line.starts_with(' ') {
            spaced += 1;
            let run = line.len() - line.trim_start_matches(' ').len();
            // One space is alignment inside a comment or a continuation, not a level.
            if run >= 2 {
                shallowest = Some(shallowest.map_or(run, |seen| seen.min(run)));
            }
        }
    }

    if tabbed > spaced {
        return Indent::Tabs;
    }
    if spaced > 0 {
        if let Some(run) = shallowest.filter(|run| (2..=8).contains(run)) {
            return Indent::Spaces(run as u16);
        }
    }

    // No evidence in the file: Go is formatted with tabs, YAML cannot have them.
    match extension {
        Some("go") => Indent::Tabs,
        Some("yml" | "yaml") => Indent::Spaces(2),
        _ => Indent::Spaces(DEFAULT_WIDTH),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_makefile_always_gets_tabs() {
        // Even one written with spaces, which is the broken file the person is
        // probably here to fix.
        assert_eq!(detect("/srv/Makefile", "all:\n    echo hi\n"), Indent::Tabs);
        assert_eq!(detect("/srv/rules.mk", ""), Indent::Tabs);
    }

    #[test]
    fn the_file_decides_when_it_shows_a_style() {
        assert_eq!(detect("/etc/app.conf", "a:\n\tb\n\tc\n  d\n"), Indent::Tabs);
        assert_eq!(
            detect("/etc/app.conf", "a:\n  b:\n    c\n"),
            Indent::Spaces(2)
        );
        assert_eq!(
            detect("/srv/x.py", "def f():\n    return 1\n"),
            Indent::Spaces(4)
        );
    }

    #[test]
    fn a_file_with_no_indentation_falls_back_to_its_name() {
        assert_eq!(detect("/srv/a.yaml", "a: 1\n"), Indent::Spaces(2));
        assert_eq!(detect("/srv/main.go", "package x\n"), Indent::Tabs);
        assert_eq!(detect("/etc/hosts", ""), Indent::Spaces(4));
    }

    #[test]
    fn a_single_space_is_alignment_and_not_a_level() {
        assert_eq!(
            detect("/srv/x.sh", "# a\n #b\nif x\n    then\n"),
            Indent::Spaces(4)
        );
    }
}
