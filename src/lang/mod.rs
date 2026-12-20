//! Translating what the person reads.
//!
//! The English sentence is the key. `tr("Unlock vault")` returns the
//! translation when there is one and the sentence itself when there is not,
//! so a screen is never blank and never shows a raw identifier. Slint's own
//! `@tr("Unlock vault")` reads the same catalogue, bundled at build time by
//! `build.rs`, which is why both sides stay in step with one file.
//!
//! **Logs are never translated.** The journal, the MCP channel, the routes in
//! `src/http` and the browser channel all stay in English, always: a report
//! has to be readable by whoever receives it, and an error code is an
//! identifier, not a sentence.
//!
//! This module does not depend on Slint, so `openptl mcp` and the native host
//! link it without pulling the interface in.

// The plural and argument helpers have no caller until the screens are
// converted, and a half-built translation layer that refuses to compile
// would block every one of those conversions.
#![allow(dead_code)]

mod catalog;
#[cfg(test)]
mod catalog_tests;
mod format;
mod locale;

use std::sync::RwLock;

pub use catalog::{available, ENGLISH};
/// Only a test asks a catalogue by name; everything else uses the language
/// in force.
#[cfg(test)]
pub use catalog::text_in;
pub use locale::{label_of, resolve};

/// The language in force. Shared because the domain renders sentences off the
/// interface thread, and a lock read is far cheaper than the formatting it
/// guards.
fn current() -> &'static RwLock<String> {
    static CURRENT: std::sync::OnceLock<RwLock<String>> = std::sync::OnceLock::new();
    CURRENT.get_or_init(|| RwLock::new(ENGLISH.to_owned()))
}

/// Puts a language in force. Unknown tags mean English.
pub fn use_language(tag: &str) {
    let chosen = if catalog::all().contains_key(tag) {
        tag.to_owned()
    } else {
        ENGLISH.to_owned()
    };
    if let Ok(mut held) = current().write() {
        *held = chosen;
    }
}

/// The tag in force.
pub fn in_force() -> String {
    current()
        .read()
        .map(|held| held.clone())
        .unwrap_or_else(|_| ENGLISH.to_owned())
}

/// Translates a sentence.
pub fn tr(english: &str) -> String {
    lookup(english).unwrap_or_else(|| english.to_owned())
}

/// Translates a sentence and fills its placeholders.
///
/// Arguments are values the person is already looking at — a host, a file
/// name, a count. Never a credential: a translated sentence is still a
/// sentence that can end up on a screenshot.
pub fn tr_args(english: &str, arguments: &[&dyn std::fmt::Display]) -> String {
    let rendered: Vec<String> = arguments.iter().map(|value| value.to_string()).collect();
    let template = lookup(english).unwrap_or_else(|| english.to_owned());
    format::render(&template, &rendered, None)
}

/// Translates a sentence that counts something.
///
/// `english` is the singular written with `{n}` and `plural` is the English
/// plural. The catalogue key is the two joined by ` | `, exactly as Slint
/// writes one, because gettext looks a plural up by the pair and not by the
/// singular alone.
pub fn tr_n(english: &str, plural: &str, count: i64) -> String {
    let tag = in_force();
    let template = catalog::all()
        .get(tag.as_str())
        .and_then(|catalogue| catalogue.plural(&format!("{english} | {plural}"), count))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            if count == 1 {
                english.to_owned()
            } else {
                plural.to_owned()
            }
        });
    format::render(&template, &[], Some(count))
}

fn lookup(english: &str) -> Option<String> {
    let tag = in_force();
    catalog::all()
        .get(tag.as_str())?
        .text(english)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests share one process, so a language left in force would leak
    /// into the next test. Every test here sets the one it needs.
    #[test]
    fn english_returns_the_sentence_itself() {
        use_language(ENGLISH);
        assert_eq!(tr("Unlock vault"), "Unlock vault");
        assert_eq!(
            tr("a sentence nobody wrote down"),
            "a sentence nobody wrote down"
        );
    }

    #[test]
    fn an_unknown_language_is_english() {
        use_language("xx-YY");
        assert_eq!(in_force(), ENGLISH);
    }

    #[test]
    fn placeholders_are_filled_in_either_language() {
        use_language(ENGLISH);
        assert_eq!(
            tr_args("Connected to {}", &[&"example.com"]),
            "Connected to example.com"
        );
    }

    #[test]
    fn the_english_plural_is_used_when_no_catalogue_answers() {
        use_language(ENGLISH);
        assert_eq!(tr_n("{n} file", "{n} files", 1), "1 file");
        assert_eq!(tr_n("{n} file", "{n} files", 3), "3 files");
        use_language(ENGLISH);
    }
}
