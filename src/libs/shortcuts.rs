//! Keyboard shortcuts: which exist, what they do and which keys trigger them.
//!
//! A single table, in Rust, so the Controls screen and whoever executes
//! read the same thing. Two lists would diverge at the first new shortcut, and the
//! screen would start promising a key that does nothing.
//!
//! The combinations live in `preferences.json`, outside the vault, for the same
//! reason as the theme: they apply before unlocking.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What a shortcut does.
///
/// One rule decides where a key answers: **inside a terminal, Ctrl+letter
/// belongs to the shell, so the same shortcut answers to Ctrl+Shift+letter
/// there.** The stored binding is the panel form; `Binding::terminal_form`
/// derives the other. The terminal-only ones answer to their binding exactly
/// as written.
///
/// New variants go at the END. Stored bindings are matched by `id`, so the
/// order is free, but the Controls screen lists them in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shortcut {
    NewConnection,
    NewTab,
    TidyBlocks,
    CloseBlock,
    OpenSettings,
    LockVault,
    TerminalCopy,
    TerminalPaste,
    TerminalSearch,
    TerminalZoomIn,
    TerminalZoomOut,
    TerminalZoomReset,
}

impl Shortcut {
    pub const ALL: [Shortcut; 12] = [
        Shortcut::NewConnection,
        Shortcut::NewTab,
        Shortcut::TidyBlocks,
        Shortcut::CloseBlock,
        Shortcut::OpenSettings,
        Shortcut::LockVault,
        Shortcut::TerminalCopy,
        Shortcut::TerminalPaste,
        Shortcut::TerminalSearch,
        Shortcut::TerminalZoomIn,
        Shortcut::TerminalZoomOut,
        Shortcut::TerminalZoomReset,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::NewConnection => "new-connection",
            Self::NewTab => "new-tab",
            Self::TidyBlocks => "tidy-blocks",
            Self::CloseBlock => "close-block",
            Self::OpenSettings => "open-settings",
            Self::LockVault => "lock-vault",
            Self::TerminalCopy => "terminal-copy",
            Self::TerminalPaste => "terminal-paste",
            Self::TerminalSearch => "terminal-search",
            Self::TerminalZoomIn => "terminal-zoom-in",
            Self::TerminalZoomOut => "terminal-zoom-out",
            Self::TerminalZoomReset => "terminal-zoom-reset",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.id() == id)
    }

    pub fn label(self) -> String {
        match self {
            Self::NewConnection => crate::lang::tr("New connection"),
            Self::NewTab => crate::lang::tr("New tab"),
            Self::TidyBlocks => crate::lang::tr("Tidy blocks"),
            Self::CloseBlock => crate::lang::tr("Close the active block"),
            Self::OpenSettings => crate::lang::tr("Open the settings"),
            Self::LockVault => crate::lang::tr("Lock the vault"),
            Self::TerminalCopy => crate::lang::tr("Copy"),
            Self::TerminalPaste => crate::lang::tr("Paste"),
            Self::TerminalSearch => crate::lang::tr("Search the terminal"),
            Self::TerminalZoomIn => crate::lang::tr("Zoom in"),
            Self::TerminalZoomOut => crate::lang::tr("Zoom out"),
            Self::TerminalZoomReset => crate::lang::tr("Reset the zoom"),
        }
    }

    /// True for what only makes sense with a terminal in focus. Those answer
    /// to their binding exactly as written, and never on the panel: a panel
    /// Ctrl+C would take copy away from every text field.
    pub fn terminal_only(self) -> bool {
        matches!(
            self,
            Self::TerminalCopy
                | Self::TerminalPaste
                | Self::TerminalSearch
                | Self::TerminalZoomIn
                | Self::TerminalZoomOut
                | Self::TerminalZoomReset
        )
    }

    /// The combination that triggers this shortcut where the focus is.
    pub fn binding_in(self, binding: &Binding, in_terminal: bool) -> Binding {
        if in_terminal && !self.terminal_only() {
            binding.terminal_form()
        } else {
            binding.clone()
        }
    }

    pub fn default_binding(self) -> Binding {
        match self {
            Self::NewConnection => Binding::ctrl("N"),
            Self::NewTab => Binding::ctrl("T"),
            Self::TidyBlocks => Binding::ctrl("L"),
            Self::CloseBlock => Binding::ctrl("W"),
            Self::OpenSettings => Binding::ctrl(","),
            // Locking is destructive for work in progress, so it takes a
            // harder chord than Ctrl+L. It carries Alt, which has no Shift
            // form: it answers as written on the panel and in a terminal, and
            // never meets the derived Ctrl+Shift+L of "tidy blocks".
            Self::LockVault => Binding::ctrl_alt("L"),
            // These already carry Shift and exist only in a terminal.
            Self::TerminalCopy => Binding::ctrl_shift("C"),
            Self::TerminalPaste => Binding::ctrl_shift("V"),
            Self::TerminalSearch => Binding::ctrl_shift("F"),
            Self::TerminalZoomIn => Binding::ctrl("="),
            Self::TerminalZoomOut => Binding::ctrl("-"),
            Self::TerminalZoomReset => Binding::ctrl("0"),
        }
    }
}

/// A combination of keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
    pub key: String,
}

impl Binding {
    fn ctrl(key: &str) -> Self {
        Self {
            ctrl: true,
            shift: false,
            alt: false,
            key: key.to_string(),
        }
    }

    fn ctrl_alt(key: &str) -> Self {
        Self {
            ctrl: true,
            shift: false,
            alt: true,
            key: key.to_string(),
        }
    }

    fn ctrl_shift(key: &str) -> Self {
        Self {
            ctrl: true,
            shift: true,
            alt: false,
            key: key.to_string(),
        }
    }

    /// The combination that triggers the same action inside a terminal.
    ///
    /// Plain Ctrl+letter gets Shift added, because the shell owns it. Anything
    /// else — a function key, Ctrl+comma, a binding that already has Shift or
    /// Alt — has no such form and answers as written: adding Shift to a
    /// symbol changes the character per keyboard layout, and a binding that
    /// already has Shift has nowhere left to go.
    pub fn terminal_form(&self) -> Binding {
        let is_letter = self.key.chars().next().is_some_and(char::is_alphabetic);
        if self.ctrl && !self.shift && !self.alt && is_letter {
            Binding {
                shift: true,
                ..self.clone()
            }
        } else {
            self.clone()
        }
    }

    /// How the combination is written on screen.
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        parts.push(&self.key);
        parts.join("+")
    }

    /// Builds the combination from what Slint delivered.
    ///
    /// Returns `None` for a lone key: a shortcut without a modifier would steal
    /// the letter from any text field. Also for the key that is only a
    /// modifier, which arrives alone while the user is still putting together
    /// the combination.
    pub fn capture(text: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Self> {
        if !ctrl && !alt {
            return None;
        }

        let key = normalize(text)?;
        Some(Self {
            ctrl,
            shift,
            alt,
            key,
        })
    }

    pub fn matches(&self, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        self.ctrl == ctrl
            && self.shift == shift
            && self.alt == alt
            && normalize(text).is_some_and(|key| key == self.key)
    }
}

/// The name of the key, without the modifiers.
///
/// With Ctrl held, Slint may deliver the letter **already resolved** as a
/// control character: Ctrl+N arrives as U+000E. Without undoing that, a
/// shortcut stored as "N" would never match the N key again.
fn normalize(text: &str) -> Option<String> {
    let first = text.chars().next()?;

    let resolved = if (first as u32) < 0x20 && first != '\t' && first != '\r' && first != '\n' {
        char::from_u32(first as u32 + 64)?
    } else {
        first
    };

    if resolved.is_control() || resolved == ' ' {
        return None;
    }

    Some(resolved.to_uppercase().to_string())
}

/// The combinations in force: the defaults, with whatever the user changed on top.
pub fn effective(custom: &BTreeMap<String, Binding>) -> Vec<(Shortcut, Binding)> {
    Shortcut::ALL
        .into_iter()
        .map(|shortcut| {
            let binding = custom
                .get(shortcut.id())
                .cloned()
                .unwrap_or_else(|| shortcut.default_binding());
            (shortcut, binding)
        })
        .collect()
}

/// Which shortcut the key triggers, on the panel or inside a terminal.
pub fn resolve(
    bindings: &[(Shortcut, Binding)],
    in_terminal: bool,
    text: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
) -> Option<Shortcut> {
    bindings
        .iter()
        .find(|(shortcut, binding)| {
            (in_terminal || !shortcut.terminal_only())
                && shortcut
                    .binding_in(binding, in_terminal)
                    .matches(text, ctrl, shift, alt)
        })
        .map(|(shortcut, _)| *shortcut)
}

/// Where two shortcuts would answer to the same key: `Some(false)` on the
/// panel, `Some(true)` inside a terminal, `None` when they never meet.
/// Checked when a combination is recorded, because one of them would be dead
/// with nothing on screen saying why.
pub fn clash(
    (first, first_binding): (Shortcut, &Binding),
    (second, second_binding): (Shortcut, &Binding),
) -> Option<bool> {
    let on_panel =
        !first.terminal_only() && !second.terminal_only() && first_binding == second_binding;
    if on_panel {
        return Some(false);
    }
    (first.binding_in(first_binding, true) == second.binding_in(second_binding, true))
        .then_some(true)
}

/// Alt+1 to Alt+9 pick that tab, in both places. Fixed, not in the table: it
/// collides with nothing in a shell, and a row for each digit would be nine
/// lines of noise. Returns the zero-based index.
pub fn tab_digit(text: &str, ctrl: bool, shift: bool, alt: bool) -> Option<usize> {
    if !alt || ctrl || shift {
        return None;
    }
    let digit = text.chars().next()?.to_digit(10)?;
    (1..=9).contains(&digit).then(|| digit as usize - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Slint delivers Ctrl+N as U+000E. Without undoing that, the shortcut
    /// stored as "N" would never match the key that stored it.
    #[test]
    fn a_control_character_is_turned_back_into_its_letter() {
        assert_eq!(normalize("\u{e}").as_deref(), Some("N"));
        assert_eq!(normalize("n").as_deref(), Some("N"));
        assert_eq!(normalize("N").as_deref(), Some("N"));
        assert_eq!(normalize(",").as_deref(), Some(","));
    }

    #[test]
    fn a_binding_captured_from_a_control_character_matches_the_plain_letter() {
        let captured = Binding::capture("\u{e}", true, false, false).unwrap();
        assert_eq!(captured.text(), "Ctrl+N");
        assert!(captured.matches("n", true, false, false));
        assert!(captured.matches("\u{e}", true, false, false));
    }

    /// Without a modifier there is no shortcut: the letter belongs to the text field.
    #[test]
    fn a_bare_key_is_never_a_shortcut() {
        assert!(Binding::capture("n", false, false, false).is_none());
        assert!(Binding::capture("n", false, true, false).is_none());
        assert!(Binding::capture("n", false, false, true).is_some());
    }

    #[test]
    fn every_shortcut_has_a_distinct_default() {
        let bindings = effective(&BTreeMap::new());
        for (shortcut, binding) in &bindings {
            for (other, other_binding) in &bindings {
                if other != shortcut {
                    assert_eq!(
                        clash((*shortcut, binding), (*other, other_binding)),
                        None,
                        "{} clashes with {}",
                        shortcut.id(),
                        other.id()
                    );
                }
            }
        }
    }

    /// The plain form answers on the panel and is left to the shell inside a terminal.
    #[test]
    fn the_plain_form_answers_on_the_panel_only() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(
            resolve(&bindings, false, "t", true, false, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(resolve(&bindings, true, "t", true, false, false), None);
    }

    /// Inside a terminal the same action answers to Ctrl+Shift+letter.
    #[test]
    fn the_shift_form_answers_inside_a_terminal() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(
            resolve(&bindings, true, "T", true, true, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(resolve(&bindings, false, "T", true, true, false), None);
    }

    /// Ctrl+C in a terminal interrupts; copying is terminal-only and takes Shift.
    #[test]
    fn interrupting_the_shell_is_not_stolen_by_copy() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(resolve(&bindings, true, "c", true, false, false), None);
        assert_eq!(resolve(&bindings, false, "c", true, false, false), None);
        assert_eq!(
            resolve(&bindings, true, "C", true, true, false),
            Some(Shortcut::TerminalCopy)
        );
        assert_eq!(resolve(&bindings, false, "C", true, true, false), None);
    }

    /// Ctrl+Shift+L inside a terminal is "tidy blocks"; locking is Ctrl+Alt+L
    /// and answers to that everywhere.
    #[test]
    fn locking_does_not_collide_with_the_shift_form_of_tidy() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(
            resolve(&bindings, true, "L", true, true, false),
            Some(Shortcut::TidyBlocks)
        );
        for in_terminal in [false, true] {
            assert_eq!(
                resolve(&bindings, in_terminal, "l", true, false, true),
                Some(Shortcut::LockVault)
            );
        }
    }

    /// A custom binding with no Shift form answers as written in both places.
    #[test]
    fn a_binding_without_a_shift_form_is_the_same_everywhere() {
        let mut custom = BTreeMap::new();
        custom.insert("new-tab".to_string(), Binding::ctrl("5"));
        custom.insert("close-block".to_string(), Binding::ctrl_shift("X"));

        let bindings = effective(&custom);
        for in_terminal in [false, true] {
            assert_eq!(
                resolve(&bindings, in_terminal, "5", true, false, false),
                Some(Shortcut::NewTab)
            );
            assert_eq!(
                resolve(&bindings, in_terminal, "X", true, true, false),
                Some(Shortcut::CloseBlock)
            );
        }
    }

    #[test]
    fn a_custom_binding_replaces_the_default() {
        let mut custom = BTreeMap::new();
        custom.insert("new-tab".to_string(), Binding::ctrl("J"));

        let bindings = effective(&custom);
        assert_eq!(resolve(&bindings, false, "t", true, false, false), None);
        assert_eq!(
            resolve(&bindings, false, "j", true, false, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            resolve(&bindings, true, "J", true, true, false),
            Some(Shortcut::NewTab)
        );
    }

    #[test]
    fn a_binding_that_meets_a_derived_form_is_a_clash() {
        // Ctrl+Shift+T as written is the terminal form of "new tab".
        let taken = Binding::ctrl_shift("T");
        let default = Shortcut::NewTab.default_binding();
        assert_eq!(
            clash((Shortcut::CloseBlock, &taken), (Shortcut::NewTab, &default)),
            Some(true)
        );
    }

    #[test]
    fn alt_digits_pick_a_tab() {
        assert_eq!(tab_digit("1", false, false, true), Some(0));
        assert_eq!(tab_digit("9", false, false, true), Some(8));
        assert_eq!(tab_digit("0", false, false, true), None);
        assert_eq!(tab_digit("1", false, false, false), None);
        assert_eq!(tab_digit("1", true, false, true), None);
    }

    #[test]
    fn every_id_survives_a_round_trip() {
        for shortcut in Shortcut::ALL {
            assert_eq!(Shortcut::parse(shortcut.id()), Some(shortcut));
        }
    }
}
