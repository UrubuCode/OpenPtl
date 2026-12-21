//! Checks on the `.slint` files, run as tests.
//!
//! Slint silently accepts things that only show up on screen: a component with
//! no base becomes 0×0 without a warning, and a callback with no handler
//! returns the type's default. Convenient for compiling a page without a
//! backend, expensive when the silence hides a defect. These tests trade the
//! silence for a build failure.

use std::fs;
use std::path::{Path, PathBuf};

/// Every `.slint` file in the project.
pub(super) fn slint_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "slint") {
                out.push(path);
            }
        }
    }

    let mut out = Vec::new();
    walk(Path::new("ui"), &mut out);
    out
}

/// Every component declares what it inherits from.
///
/// Without a base, the root is the builtin `Empty`, which outside a layout
/// takes the implicit size — zero — and is centred in the window. That is how
/// `Overlays` ended up 0×0 and took with it the connections modal, the keychain
/// drawer and the host key confirmation: the open property changed correctly,
/// there was just no area to draw in.
#[test]
fn every_component_declares_what_it_inherits() {
    let mut missing = Vec::new();

    for path in slint_files() {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for (number, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            let declaration = trimmed
                .strip_prefix("export component ")
                .or_else(|| trimmed.strip_prefix("component "));

            let Some(rest) = declaration else {
                continue;
            };
            // `Name {` with no `inherits` in the middle.
            if rest.trim_end().ends_with('{') && !rest.contains(" inherits ") {
                missing.push(format!("{}:{}: {}", path.display(), number + 1, trimmed));
            }
        }
    }

    assert!(
        missing.is_empty(),
        "a component without `inherits` becomes 0x0 and disappears from the screen:\n{}",
        missing.join("\n")
    );
}

/// Every modal and drawer clips its own panel.
///
/// With `clip`, broken geometry makes the panel vanish — an obvious symptom.
/// Without it, the content overflows and shows up loose over the page with no
/// background behind it, which is much harder to tie back to the cause.
#[test]
fn modal_and_drawer_clip_their_panel() {
    for name in ["ui/patterns/modal.slint", "ui/patterns/drawer.slint"] {
        let content = fs::read_to_string(name).unwrap_or_default();
        assert!(
            content.contains("clip: true"),
            "{} must clip its panel: without that, broken geometry leaks \
             content instead of vanishing",
            name
        );
    }
}

/// A list row must declare a minimum height, not just a height.
///
/// Inside a layout what decides is the preferred height, and a `Rectangle`
/// whose children are all positioned by hand has none: the layout crushes the
/// row to zero. That is what happened to the explorer table when the row body
/// moved into a rectangle of its own, so it could slide and gain a shadow
/// when held.
///
/// Slint refuses `height` and `min-height` together, so whatever is a list
/// item declares only `min-height`. This check is narrow on purpose: it
/// applies to the components that a `for` instantiates inside a layout.
#[test]
fn a_list_row_declares_a_minimum_height() {
    const ROWS: [&str; 1] = ["ui/components/file-line.slint"];

    for path in ROWS {
        let source = fs::read_to_string(path).expect("the list row went missing from the project");

        assert!(
            source.contains("min-height:"),
            "{path} does not declare min-height: inside a layout the row becomes 0px",
        );
    }
}
