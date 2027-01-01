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

/// Every font of the machine, ready to shape with.
///
/// Always this and never `FontSystem::new()`: `fontdb` knows no font directory
/// on Android and answers an EMPTY database there, and the first character
/// shaped against one panics.
#[cfg(not(target_os = "android"))]
pub fn system() -> FontSystem {
    FontSystem::new()
}

#[cfg(target_os = "android")]
pub fn system() -> FontSystem {
    let mut fonts = cosmic_text::fontdb::Database::new();
    fonts.load_fonts_dir("/system/fonts");
    fonts.set_monospace_family(default_family());
    fonts.set_sans_serif_family("Roboto");
    FontSystem::new_with_locale_and_db("en-US".to_string(), fonts)
}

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
    } else if cfg!(target_os = "android") {
        "Droid Sans Mono"
    } else {
        "DejaVu Sans Mono"
    }
}

/// Installed monospaced families, sorted, no duplicates.
pub fn installed_monospaced() -> Vec<String> {
    let system = system();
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
