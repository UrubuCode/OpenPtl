//! Choosing a language, and naming one.

use super::catalog;

/// How each language names itself.
///
/// In its own language on purpose: someone who opened the application in a
/// language they cannot read still recognises "Português" in the list.
const NAMES: &[(&str, &str)] = &[("en", "English"), ("pt-BR", "Português (Brasil)")];

/// The name of a tag, or the tag itself for one nobody named.
pub fn label_of(tag: &str) -> &str {
    NAMES
        .iter()
        .find(|(known, _)| *known == tag)
        .map(|(_, name)| *name)
        .unwrap_or(tag)
}

/// Which language to use, given what the person chose.
///
/// An empty choice means "follow the machine". The machine's tag is matched
/// whole first and then by its language part, so a `pt-PT` system lands on
/// `pt-BR` rather than on English — the wrong dialect is far closer than the
/// wrong language. Anything still unmatched is English.
pub fn resolve(chosen: &str) -> String {
    if !chosen.is_empty() {
        return pick(chosen);
    }
    match sys_locale::get_locale() {
        Some(system) => pick(&system),
        None => catalog::ENGLISH.to_owned(),
    }
}

fn pick(tag: &str) -> String {
    let normalized = tag.replace('_', "-");
    let available = catalog::available();

    if let Some(exact) = available
        .iter()
        .find(|known| known.eq_ignore_ascii_case(&normalized))
    {
        return (*exact).to_owned();
    }

    let language = normalized.split('-').next().unwrap_or_default();
    available
        .iter()
        .find(|known| {
            known
                .split('-')
                .next()
                .is_some_and(|part| part.eq_ignore_ascii_case(language))
        })
        .map(|known| (*known).to_owned())
        .unwrap_or_else(|| catalog::ENGLISH.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exact_tag_wins() {
        assert_eq!(pick("pt-BR"), "pt-BR");
        assert_eq!(pick("en"), "en");
    }

    /// The wrong dialect beats the wrong language.
    #[test]
    fn another_dialect_lands_on_the_one_we_have() {
        assert_eq!(pick("pt-PT"), "pt-BR");
        assert_eq!(pick("pt_BR"), "pt-BR");
        assert_eq!(pick("en-GB"), "en");
    }

    #[test]
    fn an_unknown_language_is_english() {
        assert_eq!(pick("ja-JP"), "en");
        assert_eq!(pick(""), "en");
    }

    #[test]
    fn every_available_language_names_itself() {
        for tag in catalog::available() {
            assert_ne!(label_of(tag), tag, "{tag} has no name of its own");
        }
    }
}
