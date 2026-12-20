//! Which monospaced faces this machine has, for the terminal's font picker.
//!
//! `cosmic-text` is already in the tree for the editor and brings `fontdb`,
//! which reads the system font directories (and fontconfig on Linux) in pure
//! Rust. It flags a face as monospaced from the font's own `post` table, so
//! the list is what is really installed, not a guess. Nothing new is added
//! to `Cargo.toml`.
//!
//! Reading every font on the machine takes a noticeable fraction of a second:
//! call this off the event loop.

use cosmic_text::FontSystem;

/// Faces that ship with the common systems, offered when the machine cannot
/// be enumerated at all.
const FALLBACK: &[&str] = &[
    "Consolas",
    "Cascadia Mono",
    "Courier New",
    "Menlo",
    "Monaco",
    "SF Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Ubuntu Mono",
    "Noto Sans Mono",
];

/// What the terminal draws with when nothing was chosen.
pub fn default_family() -> &'static str {
    if cfg!(target_os = "windows") {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

/// Installed monospaced families, sorted, no duplicates.
pub fn installed_monospaced() -> Vec<String> {
    let system = FontSystem::new();
    let mut names: Vec<String> = system
        .db()
        .faces()
        .filter(|face| face.monospaced)
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();

    if names.is_empty() {
        return FALLBACK.iter().map(|name| (*name).to_owned()).collect();
    }
    names
}
