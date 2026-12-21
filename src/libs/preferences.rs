//! Interface preferences that apply before the vault opens.
//!
//! Outside the vault on purpose. The theme has to be right **on the unlock
//! screen**, and there the key does not exist yet — keeping it with the settings
//! would make the product flash dark and then light on every launch.
//!
//! Also outside `AppSettings`: the local format is positional, and one more field
//! there would invalidate every existing vault. It is the same reason that led
//! `auto_sync.bin` and `sync_target.bin` to have their own file.
//!
//! In plain text, and not encrypted like those: which theme someone chose
//! says nothing about the vault, and encrypting would need the key we do not have yet.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::constants::PREFERENCES_FILE_NAME;
use crate::libs::shortcuts::Binding;

/// The chosen theme.
///
/// `System` is the default: following the system is what the user already configured
/// once, and the product has no reason to disagree without being asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemePreference {
    /// The name the interface uses. A text, and not an enum repeated on the Slint
    /// side: there are three values, and two enums to keep in sync cost
    /// more than the string comparison they would avoid.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "dark" => Self::Dark,
            "light" => Self::Light,
            _ => Self::System,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub theme: ThemePreference,
    /// Only what the user changed. Storing the defaults would also freeze
    /// choices they never made: changing a default later would not reach
    /// whoever already opened the application once.
    #[serde(default)]
    pub shortcuts: BTreeMap<String, Binding>,
    /// The editor that double-click uses. Empty means the built-in one.
    ///
    /// Stored by id and not by path: the executable moves around on an
    /// editor update, and a stored path would point at nothing.
    #[serde(default)]
    pub editor: String,
    /// Longest the vault may stay open on THIS machine, in minutes.
    ///
    /// Lives here and not in the vault because it is a property of the
    /// computer, not of the data: the laptop in a cafe and the desktop at
    /// home deserve different ceilings even when they sync the same vault.
    ///
    /// Zero means no ceiling, for whoever wants the old behaviour back.
    #[serde(default = "default_standby_lock_minutes")]
    pub standby_lock_minutes: u32,
    /// Which language the interface speaks. Empty means follow the machine.
    ///
    /// Outside the vault for the reason the theme is: the unlock screen has
    /// to be in the right language, and there is no key yet when it is drawn.
    #[serde(default)]
    pub language: String,
    /// The terminal's font family. Empty means the platform default.
    ///
    /// On this device, outside the vault, for the reason the theme is: it has to
    /// be right on the first frame, and a font installed on one machine says
    /// nothing about another.
    #[serde(default)]
    pub terminal_font: String,
    /// The terminal's font size in pixels. Zero means the default.
    ///
    /// Zero and not 13, like the connection settings: a stored default would
    /// freeze a choice nobody made.
    #[serde(default)]
    pub terminal_size: u32,
    /// The format a NEW workspace starts in: `true` is the free canvas,
    /// `false` (the default) is the split grid.
    ///
    /// Stored as the exception and not as `grid: bool` because `Default` is
    /// derived: a missing file must read as "grid", and a derived `false` for a
    /// positive flag would silently make it the old format.
    #[serde(default)]
    pub workspace_free: bool,
    /// Keep the text editor as a block in the workspace instead of in a window
    /// of its own.
    ///
    /// The default is the window, so the stored flag is the EXCEPTION, for the
    /// reason `workspace_free` is: `Default` is derived, a missing file reads
    /// `false`, and `false` has to mean "window". Storing `editor_in_window:
    /// true` instead would make a missing file mean the block, and would freeze
    /// the window as a choice for everyone who opened Settings once.
    #[serde(default)]
    pub editor_as_block: bool,
}

/// The smallest and largest terminal font size, in pixels.
pub const TERMINAL_SIZE_MIN: u32 = 8;
pub const TERMINAL_SIZE_MAX: u32 = 40;
pub const TERMINAL_SIZE_DEFAULT: u32 = 13;

impl Preferences {
    /// The size in force, always inside the range.
    pub fn terminal_size_px(&self) -> u32 {
        match self.terminal_size {
            0 => TERMINAL_SIZE_DEFAULT,
            size => size.clamp(TERMINAL_SIZE_MIN, TERMINAL_SIZE_MAX),
        }
    }
}

/// Two hours. Long enough to not interrupt a work session, short enough
/// that a forgotten machine does not stay open overnight.
fn default_standby_lock_minutes() -> u32 {
    120
}

fn path() -> Option<PathBuf> {
    // A rehearsal neither reads nor changes the user's choice.
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("OPENPTL_E2E_DIR") {
        return Some(PathBuf::from(dir).join(PREFERENCES_FILE_NAME));
    }
    let dirs = directories::ProjectDirs::from("com", "urubucode", "openptl")?;
    Some(dirs.config_dir().join(PREFERENCES_FILE_NAME))
}

/// Reads the preferences. A missing, unreadable or corrupted file means the default:
/// it is only appearance, and refusing to open because of it would be disproportionate.
pub fn load() -> Preferences {
    let Some(path) = path() else {
        return Preferences::default();
    };

    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save(preferences: &Preferences) -> anyhow::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    fs::write(path, serde_json::to_vec_pretty(preferences)?)?;
    Ok(())
}

/// Writes only the theme, preserving the rest.
///
/// It exists so no caller builds a `Preferences` from scratch: building one
/// and saving it would erase the shortcuts the other one just wrote. Reading, changing the
/// field and writing is the only correct way while it is a single file.
pub fn set_theme(theme: ThemePreference) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.theme = theme;
    save(&preferences)
}

/// Writes only the changed shortcuts, preserving the rest.
pub fn set_shortcuts(shortcuts: BTreeMap<String, Binding>) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.shortcuts = shortcuts;
    save(&preferences)
}

/// Writes only the chosen editor, preserving the rest.
pub fn set_editor(editor: String) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.editor = editor;
    save(&preferences)
}

pub fn set_standby_lock_minutes(minutes: u32) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.standby_lock_minutes = minutes;
    save(&preferences)
}

/// Writes only the chosen language, preserving the rest.
pub fn set_language(language: String) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.language = language;
    save(&preferences)
}

/// Writes only the terminal font, preserving the rest. Empty means the default.
pub fn set_terminal_font(family: String) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.terminal_font = family;
    save(&preferences)
}

/// Writes only the terminal font size, preserving the rest.
pub fn set_terminal_size(size: u32) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.terminal_size = size;
    save(&preferences)
}

/// Writes only the format new workspaces start in, preserving the rest.
pub fn set_workspace_free(free: bool) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.workspace_free = free;
    save(&preferences)
}

/// Writes only where the text editor opens, preserving the rest.
pub fn set_editor_as_block(as_block: bool) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.editor_as_block = as_block;
    save(&preferences)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No file, or a file written before the setting existed, opens the window.
    #[test]
    fn the_editor_defaults_to_its_own_window() {
        assert!(!Preferences::default().editor_as_block);
        let old: Preferences = serde_json::from_str(r#"{"language":"pt-BR"}"#).unwrap();
        assert!(!old.editor_as_block);
        let chosen: Preferences = serde_json::from_str(r#"{"editor_as_block":true}"#).unwrap();
        assert!(chosen.editor_as_block);
    }

    /// A missing file or an older one must open the grid, the default format.
    #[test]
    fn a_new_workspace_defaults_to_the_grid() {
        assert!(!Preferences::default().workspace_free);
        let old: Preferences = serde_json::from_str(r#"{"language":"pt-BR"}"#).unwrap();
        assert!(!old.workspace_free);
    }

    #[test]
    fn the_default_is_to_follow_the_system() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
        assert_eq!(Preferences::default().theme.as_str(), "system");
    }

    /// An unknown value becomes "follow the system", and not an error: a file
    /// written by a future version cannot keep the application from opening.
    #[test]
    fn an_unknown_theme_falls_back_to_the_system() {
        assert_eq!(ThemePreference::parse("dark"), ThemePreference::Dark);
        assert_eq!(ThemePreference::parse("light"), ThemePreference::Light);
        assert_eq!(ThemePreference::parse("sepia"), ThemePreference::System);
        assert_eq!(ThemePreference::parse(""), ThemePreference::System);
    }

    #[test]
    fn the_name_survives_a_round_trip() {
        for theme in [
            ThemePreference::System,
            ThemePreference::Dark,
            ThemePreference::Light,
        ] {
            assert_eq!(ThemePreference::parse(theme.as_str()), theme);
        }
    }

    /// The `terminal_renderer` field of the preview builds no longer exists.
    /// A file that still carries it must load with everything else intact; the
    /// field is dropped the next time the file is written.
    #[test]
    fn a_stored_terminal_renderer_is_ignored() {
        let raw = r#"{"terminal_font":"Cascadia Mono","terminal_renderer":"surface"}"#;
        let loaded: Preferences = serde_json::from_str(raw).expect("must still load");
        assert_eq!(loaded.terminal_font, "Cascadia Mono");
        let written = serde_json::to_string(&loaded).unwrap();
        assert!(!written.contains("terminal_renderer"));
    }
}
