//! The colour theme, applied to each window.
//!
//! The preference lives outside the vault (`libs/preferences.rs`) because it
//! has to apply on the unlock screen. From here it goes to the `Theme` global,
//! which resolves the "follow the system" case by itself — it is Slint that
//! knows the system scheme, not us.
//!
//! Applying window by window is not redundancy: Slint globals **are not shared
//! between windows**. A detached window is born with the default and would be
//! dark in a light product if nobody told it otherwise.

use std::cell::Cell;

use slint::ComponentHandle;

use super::{AppWindow, BlockWindow, Theme};
use crate::libs::preferences::{self, ThemePreference};

thread_local! {
    /// What applies now, for the windows that are born later.
    static CURRENT: Cell<ThemePreference> = const { Cell::new(ThemePreference::System) };
}

/// Reads the disk and applies it to the main window.
pub fn bind(window: &AppWindow) {
    let chosen = preferences::load().theme;
    CURRENT.set(chosen);
    window
        .global::<Theme>()
        .set_preference(chosen.as_str().into());
}

/// Changes the theme, stores it and applies it. Returns what ended up in force.
pub fn choose(window: &AppWindow, value: &str) -> ThemePreference {
    let chosen = ThemePreference::parse(value);
    CURRENT.set(chosen);
    window
        .global::<Theme>()
        .set_preference(chosen.as_str().into());

    // Failing to store does not undo the choice: the theme is already on
    // screen, and only the memory between sessions is lost. Saying "I could
    // not" about a colour would be more noise than help.
    let _ = preferences::set_theme(chosen);

    // The editor's window has its own `Theme` and a picture made in the old colours.
    super::editor_window::theme_changed(window);

    chosen
}

/// The theme in force, for a window that was just born.
pub fn apply_to_block(window: &BlockWindow) {
    let chosen = CURRENT.get();
    window
        .global::<Theme>()
        .set_preference(chosen.as_str().into());
}

/// What is in force, so the interface can show it as chosen.
pub fn current() -> ThemePreference {
    CURRENT.get()
}
