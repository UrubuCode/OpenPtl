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
/// The panel ones only fire when nobody else wanted the key — see
/// `ui/main.slint`. The terminal ones are resolved before the bytes go to
/// the server, because there the key is content.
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
}

impl Shortcut {
    pub const ALL: [Shortcut; 8] = [
        Shortcut::NewConnection,
        Shortcut::NewTab,
        Shortcut::TidyBlocks,
        Shortcut::CloseBlock,
        Shortcut::OpenSettings,
        Shortcut::LockVault,
        Shortcut::TerminalCopy,
        Shortcut::TerminalPaste,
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
        }
    }

    /// Where the shortcut applies. The terminal is a separate scope because there almost
    /// every key belongs to the server.
    ///
    /// An identifier, not a label: Slint filters the list on it and `resolve`
    /// matches on it. What a person reads is `scope_label`.
    pub fn scope(self) -> &'static str {
        match self {
            Self::TerminalCopy | Self::TerminalPaste => "terminal",
            _ => "panel",
        }
    }

    pub fn default_binding(self) -> Binding {
        match self {
            Self::NewConnection => Binding::ctrl("N"),
            Self::NewTab => Binding::ctrl("T"),
            Self::TidyBlocks => Binding::ctrl("L"),
            Self::CloseBlock => Binding::ctrl("W"),
            Self::OpenSettings => Binding::ctrl(","),
            // Locking takes Shift: it is destructive for work in progress, and
            // a clumsy Ctrl+L must not bring the sessions down.
            Self::LockVault => Binding::ctrl_shift("L"),
            // In the terminal, Ctrl+C and Ctrl+V belong to the server: interrupting
            // is what everyone expects of Ctrl+C in a shell. Hence the Shift.
            Self::TerminalCopy => Binding::ctrl_shift("C"),
            Self::TerminalPaste => Binding::ctrl_shift("V"),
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

    fn ctrl_shift(key: &str) -> Self {
        Self {
            ctrl: true,
            shift: true,
            alt: false,
            key: key.to_string(),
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

/// Which shortcut of that scope the key triggers.
pub fn resolve(
    bindings: &[(Shortcut, Binding)],
    scope: &str,
    text: &str,
    ctrl: bool,
    shift: bool,
    alt: bool,
) -> Option<Shortcut> {
    bindings
        .iter()
        .find(|(shortcut, binding)| {
            shortcut.scope() == scope && binding.matches(text, ctrl, shift, alt)
        })
        .map(|(shortcut, _)| *shortcut)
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
            let clashes = bindings
                .iter()
                .filter(|(other, text)| {
                    other != shortcut && other.scope() == shortcut.scope() && text == binding
                })
                .count();
            assert_eq!(clashes, 0, "{} colide no escopo", shortcut.id());
        }
    }

    /// Ctrl+C in the terminal belongs to the server; copying takes Shift.
    #[test]
    fn interrupting_the_shell_is_not_stolen_by_copy() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(
            resolve(&bindings, "terminal", "c", true, false, false),
            None
        );
        assert_eq!(
            resolve(&bindings, "terminal", "C", true, true, false),
            Some(Shortcut::TerminalCopy)
        );
    }

    /// The scope separates: a panel shortcut does not answer in the terminal.
    #[test]
    fn a_scope_only_answers_for_itself() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(
            resolve(&bindings, "panel", "t", true, false, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            resolve(&bindings, "terminal", "t", true, false, false),
            None
        );
    }

    #[test]
    fn a_custom_binding_replaces_the_default() {
        let mut custom = BTreeMap::new();
        custom.insert("new-tab".to_string(), Binding::ctrl_shift("T"));

        let bindings = effective(&custom);
        assert_eq!(resolve(&bindings, "panel", "t", true, false, false), None);
        assert_eq!(
            resolve(&bindings, "panel", "T", true, true, false),
            Some(Shortcut::NewTab)
        );
    }

    #[test]
    fn every_id_survives_a_round_trip() {
        for shortcut in Shortcut::ALL {
            assert_eq!(Shortcut::parse(shortcut.id()), Some(shortcut));
        }
    }
}
