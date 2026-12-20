//! What a catalogue has to satisfy, checked on every build.
//!
//! A translation cannot be proved right by a machine, but three ways of
//! being wrong can be caught, and each of them is silent at runtime: a
//! placeholder dropped so a value never appears, a plural with the wrong
//! number of forms, and an entry whose English sentence no longer exists in
//! the source, left behind by an edit that reworded the screen.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::catalog::{BUNDLED, PLURAL_KEY};

/// The placeholders a sentence uses, as written.
///
/// `{{` is a literal brace and not a placeholder. Order is dropped: a
/// translation is allowed, and often obliged, to reorder them.
fn placeholders(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text.chars().peekable();
    while let Some(character) = rest.next() {
        if character != '{' {
            continue;
        }
        if rest.peek() == Some(&'{') {
            rest.next();
            continue;
        }
        let mut name = String::new();
        for inner in rest.by_ref() {
            if inner == '}' {
                break;
            }
            name.push(inner);
        }
        found.insert(name);
    }
    found
}

fn entries(raw: &str) -> Vec<(String, serde_json::Value)> {
    let parsed: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(raw).expect("the catalogue parses");
    parsed
        .into_iter()
        .filter(|(key, _)| key != PLURAL_KEY)
        .collect()
}

/// How many forms the catalogue's rule asks for.
fn forms_wanted(raw: &str) -> usize {
    let parsed: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(raw).expect("the catalogue parses");
    parsed
        .get(PLURAL_KEY)
        .and_then(serde_json::Value::as_str)
        .and_then(|rule| rule.split("nplurals=").nth(1))
        .and_then(|rest| rest.split(';').next())
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(2)
}

/// A translation that drops a placeholder loses a value with no error: the
/// sentence still renders, just without the host, the count or the file.
#[test]
fn every_translation_keeps_the_placeholders_of_its_english() {
    for (tag, raw) in BUNDLED {
        for (english, translation) in entries(raw) {
            // A plural key holds both English forms; the count is what both
            // sides must carry, and `{n}` is the only name it has.
            let source: BTreeSet<String> = placeholders(&english);
            let texts: Vec<String> = match translation {
                serde_json::Value::String(text) => vec![text],
                serde_json::Value::Array(forms) => forms
                    .into_iter()
                    .map(|form| form.as_str().unwrap_or_default().to_owned())
                    .collect(),
                other => panic!("{tag}: {english:?} is {other}"),
            };
            for text in texts {
                let used = placeholders(&text);
                let invented: Vec<_> = used.difference(&source).collect();
                assert!(
                    invented.is_empty(),
                    "{tag}: {text:?} uses {invented:?}, which {english:?} does not have"
                );

                // A form may spell the count out — "Uma linha" reads better
                // than "1 linha" — so `{n}` is the one placeholder a
                // translation is allowed to leave out. Dropping any other
                // loses a value the sentence was written to show.
                let dropped: Vec<_> = source
                    .difference(&used)
                    .filter(|name| name.as_str() != "n")
                    .collect();
                assert!(
                    dropped.is_empty(),
                    "{tag}: {text:?} drops {dropped:?} from {english:?}"
                );
            }
        }
    }
}

/// A plural with too few forms silently shows the last one it has.
#[test]
fn every_plural_has_the_forms_its_rule_asks_for() {
    for (tag, raw) in BUNDLED {
        let wanted = forms_wanted(raw);
        for (english, translation) in entries(raw) {
            let serde_json::Value::Array(forms) = translation else {
                assert!(
                    !english.contains(" | "),
                    "{tag}: {english:?} looks like a plural but has one form"
                );
                continue;
            };
            assert_eq!(
                forms.len(),
                wanted,
                "{tag}: {english:?} has {} forms, the rule asks for {wanted}",
                forms.len()
            );
            assert!(
                english.contains(" | "),
                "{tag}: {english:?} has plural forms, so the key must be \
                 `singular | plural`"
            );
        }
    }
}

/// Every file the catalogue could be keyed from, read once.
fn sources() -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut text = String::new();
    for directory in ["src", "ui"] {
        collect(&root.join(directory), &mut text);
    }
    join_continuations(&text)
}

/// Rust lets a long literal continue on the next line with a trailing
/// backslash, and the two halves are one sentence to the compiler. Putting
/// them back together is what lets this file look a whole sentence up.
fn join_continuations(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.split("\\\n");
    if let Some(first) = rest.next() {
        out.push_str(first);
    }
    for piece in rest {
        out.push_str(piece.trim_start());
    }
    out
}

fn collect(directory: &Path, into: &mut String) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, into);
        } else if path.extension().is_some_and(|k| k == "rs" || k == "slint") {
            if let Ok(content) = fs::read_to_string(&path) {
                into.push_str(&content);
                into.push('\n');
            }
        }
    }
}

/// An entry nobody asks for is a translation of a sentence that no longer
/// exists. It costs nothing at runtime and it is exactly how a catalogue
/// rots: the dead lines outnumber the live ones and nobody trusts the file.
#[test]
fn no_entry_translates_a_sentence_the_source_no_longer_has() {
    let source = sources();
    let mut orphans = Vec::new();

    for (tag, raw) in BUNDLED {
        for (english, _) in entries(raw) {
            // A plural key is two sentences joined for gettext's benefit;
            // the source writes them apart.
            let wanted: Vec<&str> = english.split(" | ").collect();
            // An explicit context travels in the key; the source writes the
            // sentence alone, with the context beside it.
            let present = wanted.iter().all(|part| {
                let part = part.rsplit('\u{4}').next().unwrap_or(part);
                source.contains(&format!("\"{part}\""))
            });
            if !present {
                orphans.push(format!("{tag}: {english:?}"));
            }
        }
    }

    assert!(
        orphans.is_empty(),
        "{} entries translate a sentence no longer in the source:\n{}",
        orphans.len(),
        orphans.join("\n")
    );
}
