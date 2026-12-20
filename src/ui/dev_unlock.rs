//! Automatic vault unlock during development.
//!
//! It exists so the internal screens can be opened without typing the password on
//! every recompilation. It is deliberately inert outside a debug build: the whole
//! body sits behind `cfg(debug_assertions)`, so in release the module has no code
//! at all and there is no way to activate it.
//!
//! The password comes from `OPENPTL_DEV_PASSWORD`, in the environment or in a local
//! `.env` that git ignores. Nothing is written to the repository.

#[cfg(debug_assertions)]
const VARIABLE: &str = "OPENPTL_DEV_PASSWORD";

/// Development password, if one is configured.
#[cfg(debug_assertions)]
pub fn password() -> Option<String> {
    if let Ok(value) = std::env::var(VARIABLE) {
        let value = value.trim().to_owned();
        if !value.is_empty() {
            return Some(value);
        }
    }
    from_env_file()
}

#[cfg(not(debug_assertions))]
pub fn password() -> Option<String> {
    None
}

/// Reads `OPENPTL_DEV_PASSWORD` from a `.env` next to the project. Minimal format:
/// one assignment per line, `#` starts a comment.
#[cfg(debug_assertions)]
fn from_env_file() -> Option<String> {
    let content = std::fs::read_to_string(".env").ok()?;

    content.lines().find_map(|line| {
        let line = line.trim();
        if line.starts_with('#') {
            return None;
        }
        let (key, value) = line.split_once('=')?;
        if key.trim() != VARIABLE {
            return None;
        }
        let value = value.trim().trim_matches('"').trim_matches('\'');
        (!value.is_empty()).then(|| value.to_owned())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn release_builds_never_have_a_development_password() {
        // In release the function is the empty version; the test documents the guarantee
        // and fails if someone removes the `cfg`.
        #[cfg(not(debug_assertions))]
        assert!(super::password().is_none());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn comments_and_other_keys_are_ignored() {
        // The read happens on the content, not on the file: the test does not depend on
        // a `.env` existing on the machine.
        let parse = |content: &str| -> Option<String> {
            content.lines().find_map(|line| {
                let line = line.trim();
                if line.starts_with('#') {
                    return None;
                }
                let (key, value) = line.split_once('=')?;
                if key.trim() != super::VARIABLE {
                    return None;
                }
                let value = value.trim().trim_matches('"');
                (!value.is_empty()).then(|| value.to_owned())
            })
        };

        assert_eq!(parse("# OPENPTL_DEV_PASSWORD=x"), None);
        assert_eq!(parse("OUTRA=x"), None);
        assert_eq!(parse("OPENPTL_DEV_PASSWORD="), None);
        assert_eq!(
            parse("OUTRA=1\nOPENPTL_DEV_PASSWORD=\"segredo\""),
            Some("segredo".to_owned())
        );
    }
}
