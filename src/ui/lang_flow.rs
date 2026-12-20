//! The language of the interface, chosen once and applied everywhere.
//!
//! Two sides read the same catalogue. Slint's `@tr` reads the copy bundled
//! into the binary by `build.rs`, and `crate::lang` reads the same JSON for
//! the sentences the domain builds. Both have to be pointed at the language
//! together, which is the whole reason this file exists.
//!
//! Unlike the theme, this is **not** applied window by window.
//! `select_bundled_translation` sets the language on the Slint context of
//! this thread, every `@tr` is a binding that depends on it, and so every
//! window — the detached block included — follows on its own.

use slint::ComponentHandle;

use super::{AppWindow, SelectOption, SettingsStore};
use crate::lang;
use crate::libs::preferences;

/// Reads the preference, puts the language in force and fills the picker.
pub fn bind(window: &AppWindow) {
    let chosen = preferences::load().language;
    apply(&lang::resolve(&chosen));

    publish(window, &chosen);

    let handle = window.as_weak();
    window
        .global::<SettingsStore>()
        .on_language_chosen(move |tag| {
            let Some(window) = handle.upgrade() else {
                return;
            };
            choose(&window, &tag);
        });
}

/// Switches language, writes it down and refreshes what Rust had rendered.
pub fn choose(window: &AppWindow, tag: &str) {
    apply(&lang::resolve(tag));

    // Failing to write does not undo the choice: the screen already changed,
    // and only the memory between sessions is lost.
    let _ = preferences::set_language(tag.to_owned());

    publish(window, tag);
    let store = window.global::<SettingsStore>();

    // Every `@tr` refreshed itself. What did not is the text Rust pushed into
    // a store before the switch — a status line, an error already on screen.
    // Those are transient by nature, so they are cleared rather than
    // re-rendered: a stale sentence in the previous language is worse than
    // none, and the next action writes a fresh one.
    store.set_message(Default::default());
    store.set_password_message(Default::default());
}

/// Puts a language in force on both sides.
fn apply(tag: &str) {
    lang::use_language(tag);

    // English is the literal in the source, so it is index zero of the
    // bundle and needs no catalogue. A tag with no bundle leaves the
    // interface in English, which is exactly the fallback we want.
    let _ = slint::select_bundled_translation(tag);
}

/// The languages on offer, each named in itself.
fn options() -> slint::ModelRc<SelectOption> {
    let rows: Vec<SelectOption> = lang::available()
        .into_iter()
        .map(|tag| SelectOption {
            id: tag.into(),
            label: lang::label_of(tag).into(),
        })
        .collect();
    slint::ModelRc::new(slint::VecModel::from(rows))
}

/// Puts the chosen tag and its name on the picker.
fn publish(window: &AppWindow, chosen: &str) {
    let store = window.global::<SettingsStore>();
    store.set_language(chosen.into());
    store.set_language_label(label_for(chosen).into());
    store.set_languages(options());
}

/// What the picker shows as chosen. An empty tag is the machine's choice,
/// named by the language it actually resolved to so the line is never blank.
fn label_for(chosen: &str) -> String {
    if chosen.is_empty() {
        return lang::tr("Follow the system");
    }
    lang::label_of(chosen).to_owned()
}

#[cfg(test)]
mod tests {
    use crate::lang;

    /// The gate of the whole translation layer.
    ///
    /// `build.rs` turns every `lang/*.json` into a catalogue the Slint
    /// compiler bundles into the generated module. If that pipeline breaks —
    /// a renamed directory, a catalogue that stopped parsing — every `@tr`
    /// silently keeps showing English and nothing else fails.
    ///
    /// It reads the generated source rather than calling
    /// `select_bundled_translation`, which answers `NoTranslationsBundled`
    /// until a component exists and so cannot be asked from a unit test.
    #[test]
    fn every_catalogue_reached_the_bundle() {
        let generated = std::path::Path::new(env!("OUT_DIR")).join("main.rs");
        let source = std::fs::read_to_string(&generated).expect("the generated interface");

        assert!(
            source.contains("set_static_bundled_languages"),
            "the interface was compiled without bundled translations"
        );

        for tag in lang::available() {
            if tag == lang::ENGLISH {
                // English is the literal in the source, never a catalogue.
                continue;
            }
            assert!(
                source.contains(&format!("\"{tag}\"")),
                "{tag} is in lang/ but did not reach the bundle"
            );
        }
    }

    /// Proves the catalogue the binary reads and the one Slint bundled are
    /// the same file, which is the only reason one JSON can serve both.
    ///
    /// It asks the catalogue by name instead of putting a language in force:
    /// the language in force is global, so a test that switched it would race
    /// every other test running beside it in the same process.
    #[test]
    fn the_domain_reads_the_same_catalogue_the_interface_does() {
        let generated = std::path::Path::new(env!("OUT_DIR")).join("main.rs");
        let source = std::fs::read_to_string(&generated).expect("the generated interface");

        let translated = lang::text_in("pt-BR", "Theme").expect("the domain has the sentence");
        assert_ne!(translated, "Theme");
        assert!(
            source.contains(translated),
            "the interface bundled a different text for the same sentence"
        );
    }
}
