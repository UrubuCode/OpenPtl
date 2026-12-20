//! The catalogues, compiled into the binary.
//!
//! Every language ships inside the executable. None is read from disk, for
//! the reason the build script states: the approval dialogs are where the
//! person decides, and a file any process of this user could rewrite would
//! be able to reword the question they are answering.
//!
//! English is never a catalogue. It is the key, so it cannot be missing, and
//! an entry nobody translated falls back to it one sentence at a time.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The key carrying a catalogue's plural rule rather than a sentence.
pub(super) const PLURAL_KEY: &str = "@plural";

/// A language the binary carries, and its catalogue as raw JSON.
///
/// Listed by hand because `include_str!` takes a literal. A new language is
/// a file in `lang/` and a line here, and the test below refuses a line
/// whose catalogue does not parse.
pub(super) const BUNDLED: &[(&str, &str)] = &[("pt-BR", include_str!("../../lang/pt-BR.json"))];

/// What English is called, for the picker and for `Language::tag`.
pub const ENGLISH: &str = "en";

/// A parsed catalogue: the English sentence maps to the translation, or to
/// the plural forms in the order the rule numbers them.
#[derive(Debug, Default)]
pub struct Catalog {
    entries: BTreeMap<String, Vec<String>>,
    plural: String,
}

impl Catalog {
    fn parse(raw: &str) -> Self {
        let parsed: BTreeMap<String, serde_json::Value> =
            serde_json::from_str(raw).unwrap_or_default();
        let mut entries = BTreeMap::new();
        let mut plural = String::new();

        for (key, value) in parsed {
            if key == PLURAL_KEY {
                plural = value.as_str().unwrap_or_default().to_owned();
                continue;
            }
            let forms = match value {
                serde_json::Value::String(text) => vec![text],
                serde_json::Value::Array(list) => list
                    .into_iter()
                    .map(|form| form.as_str().unwrap_or_default().to_owned())
                    .collect(),
                _ => continue,
            };
            entries.insert(key, forms);
        }

        Self { entries, plural }
    }

    /// The translation of a sentence, or `None` so the caller keeps English.
    pub fn text(&self, english: &str) -> Option<&str> {
        self.entries
            .get(english)
            .and_then(|forms| forms.first())
            .map(String::as_str)
            .filter(|form| !form.is_empty())
    }

    /// The plural form this count calls for.
    pub fn plural(&self, english: &str, count: i64) -> Option<&str> {
        let forms = self.entries.get(english)?;
        let index = plural_index(&self.plural, count).min(forms.len().saturating_sub(1));
        forms
            .get(index)
            .map(String::as_str)
            .filter(|f| !f.is_empty())
    }
}

/// Which plural form a count selects.
///
/// Only the handful of rules the shipped catalogues actually declare are
/// understood, matched on the whole header string. A rule nobody recognises
/// behaves like English, which is wrong in a visible, reportable way rather
/// than wrong silently in the arithmetic.
fn plural_index(rule: &str, count: i64) -> usize {
    let compact: String = rule.chars().filter(|c| !c.is_whitespace()).collect();
    match compact.as_str() {
        // Portuguese, French: zero goes with the singular.
        "nplurals=2;plural=(n>1);" => usize::from(count > 1),
        _ => usize::from(count != 1),
    }
}

/// The translation a NAMED language gives a sentence, without putting that
/// language in force.
///
/// For tests. The language in force is global, because the domain renders
/// sentences off the interface thread; a test that switched it would race
/// every other test in the same process.
pub fn text_in(tag: &str, english: &str) -> Option<&'static str> {
    all().get(tag)?.text(english)
}

/// Every catalogue, parsed once.
pub fn all() -> &'static BTreeMap<&'static str, Catalog> {
    static PARSED: OnceLock<BTreeMap<&'static str, Catalog>> = OnceLock::new();
    PARSED.get_or_init(|| {
        BUNDLED
            .iter()
            .map(|(tag, raw)| (*tag, Catalog::parse(raw)))
            .collect()
    })
}

/// The tags the person may choose from: English first, then the catalogues.
pub fn available() -> Vec<&'static str> {
    let mut tags = vec![ENGLISH];
    tags.extend(BUNDLED.iter().map(|(tag, _)| *tag));
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A catalogue that does not parse would silently become an empty one,
    /// and every screen would quietly fall back to English.
    #[test]
    fn every_bundled_catalogue_parses() {
        for (tag, raw) in BUNDLED {
            let parsed: Result<BTreeMap<String, serde_json::Value>, _> = serde_json::from_str(raw);
            assert!(parsed.is_ok(), "{tag} is not a catalogue");
            assert!(!all()[tag].entries.is_empty(), "{tag} is empty");
        }
    }

    #[test]
    fn english_is_not_a_catalogue() {
        assert!(!BUNDLED.iter().any(|(tag, _)| *tag == ENGLISH));
        assert_eq!(available().first(), Some(&ENGLISH));
    }

    #[test]
    fn portuguese_keeps_zero_with_the_singular() {
        let rule = "nplurals=2; plural=(n > 1);";
        assert_eq!(plural_index(rule, 0), 0);
        assert_eq!(plural_index(rule, 1), 0);
        assert_eq!(plural_index(rule, 2), 1);
    }

    #[test]
    fn english_keeps_zero_with_the_plural() {
        assert_eq!(plural_index("", 0), 1);
        assert_eq!(plural_index("", 1), 0);
    }
}
