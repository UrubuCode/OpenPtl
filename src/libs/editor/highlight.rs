//! Syntax highlighting, from syntect to `cosmic-text` attributes.
//!
//! Written by hand because cosmic-text's `SyntaxEditor` wires up syntect with the
//! default features, which bring Oniguruma — a C library. Here syntect
//! comes in with `regex-fancy`, which is pure Rust, and the translation of style into
//! `AttrsList` is left to us.

use cosmic_text::{Attrs, AttrsList, Buffer, Color, Family, FontSystem, Shaping, Style, Weight};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

/// The colours the editor uses outside the highlighting.
#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color,
    pub text: Color,
    pub cursor: Color,
    pub selection: Color,
    pub selected_text: Color,
}

/// Decides the colour of each run of each line.
pub struct Highlighter {
    syntaxes: SyntaxSet,
    themes: ThemeSet,
    /// Which theme to use. Switched when the product goes from light to dark.
    dark: bool,
}

impl Highlighter {
    pub fn new() -> Self {
        Self {
            // The built-in sets cover what is edited over SSH: conf,
            // ini, json, yaml, shell, and the common languages. Loading
            // grammars from disk would be a folder to distribute.
            syntaxes: SyntaxSet::load_defaults_newlines(),
            themes: ThemeSet::load_defaults(),
            dark: true,
        }
    }

    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
    }

    pub fn is_dark(&self) -> bool {
        self.dark
    }

    fn theme_name(&self) -> &'static str {
        // Two built-in themes, one for each background: the light highlighting on a
        // dark background loses contrast on comments, which are precisely
        // what is already discreet on purpose.
        if self.dark {
            "base16-ocean.dark"
        } else {
            "InspiredGitHub"
        }
    }

    /// Applies the highlighting to the whole buffer.
    ///
    /// Line by line, with the parser state carried across: a block
    /// comment opened on one line paints the following ones, and restarting the parser on
    /// every line would lose exactly that.
    pub fn apply(&mut self, path: &str, buffer: &mut Buffer, fonts: &mut FontSystem) {
        let syntax = self
            // `find_syntax_for_file` OPENS the path on the LOCAL disk when the
            // extension is not enough. The path comes from the server: on Windows a
            // `//attacker/share` would become a UNC path, and opening it triggers
            // SMB authentication — the account's hash leaves the machine. Here only the
            // name is looked at, never the disk.
            .syntaxes
            .find_syntax_by_extension(extension(path))
            .or_else(|| {
                fallback_grammar(extension(path))
                    .and_then(|name| self.syntaxes.find_syntax_by_name(name))
            })
            .unwrap_or_else(|| self.syntaxes.find_syntax_plain_text());

        let theme = &self.themes.themes[self.theme_name()];
        let mut state = HighlightLines::new(syntax, theme);
        let base = Attrs::new().family(Family::Monospace);

        for line in buffer.lines.iter_mut() {
            let text = line.text().to_string();
            let mut attrs = AttrsList::new(&base);

            // syntect expects the line break to close what the line
            // opens; the buffer keeps the lines without it.
            let with_ending = format!("{text}\n");
            let mut cursor = 0usize;

            for piece in LinesWithEndings::from(&with_ending) {
                let Ok(spans) = state.highlight_line(piece, &self.syntaxes) else {
                    break;
                };

                for (style, fragment) in spans {
                    let end = (cursor + fragment.len()).min(text.len());
                    if cursor < end {
                        attrs.add_span(cursor..end, &paint(&base, style));
                    }
                    cursor += fragment.len();
                }
            }

            line.set_attrs_list(attrs);
            // Without this the line keeps its old shape and the new colours do not
            // reach the screen.
            line.reset_shaping();
        }

        buffer.shape_until_scroll(fonts, false);
        let _ = Shaping::Advanced;
    }
}

/// Translates a syntect style into cosmic-text attributes.
fn paint<'a>(base: &Attrs<'a>, style: syntect::highlighting::Style) -> Attrs<'a> {
    let colour = style.foreground;
    let mut attrs = base.clone().color(Color::rgb(colour.r, colour.g, colour.b));

    if style.font_style.contains(FontStyle::BOLD) {
        attrs = attrs.weight(Weight::BOLD);
    }
    if style.font_style.contains(FontStyle::ITALIC) {
        attrs = attrs.style(Style::Italic);
    }

    attrs
}

/// Approximate grammar for extensions syntect does not know.
///
/// Precisely the ones most edited over SSH are left out of the built-in
/// sets: `ini`, `conf`, `cfg`, `env`, `service`, `toml`. All of them are
/// `key = value` with `#` for comments, which is what "Java Properties"
/// describes — it is not the right grammar, it is the closest, and it colours comments,
/// key and value, which is what matters here.
///
/// `ts` falls into JavaScript by the same criterion: TypeScript is JavaScript with
/// annotations, and the highlighting is rarely wrong.
///
/// An explicit map and not a heuristic: getting the grammar wrong paints the whole file
/// a single colour, and it is better to fall back to plain text than to something wrong.
fn fallback_grammar(ext: &str) -> Option<&'static str> {
    match ext {
        "ini" | "conf" | "cfg" | "env" | "service" | "socket" | "timer" | "toml" | "properties"
        | "repo" | "desktop" => Some("Java Properties"),
        "ts" | "tsx" | "mjs" | "cjs" | "jsx" => Some("JavaScript"),
        "bash" | "zsh" | "profile" | "bashrc" => Some("Bourne Again Shell (bash)"),
        _ => None,
    }
}
/// The extension, for when the whole name tells syntect nothing.
fn extension(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext,
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hidden file without an extension has no extension: the dot is part of the name.
    #[test]
    fn a_leading_dot_is_not_an_extension() {
        assert_eq!(extension("/etc/nginx.conf"), "conf");
        assert_eq!(extension("/root/.bashrc"), "");
        assert_eq!(extension("/root/sem-ponto"), "");
        assert_eq!(extension("a.b.c"), "c");
    }

    /// The highlighting must find a grammar for what is edited over SSH.
    /// What is edited over SSH needs highlighting, even if approximate.
    #[test]
    fn the_usual_remote_files_all_resolve_to_a_grammar() {
        let syntaxes = SyntaxSet::load_defaults_newlines();

        for ext in [
            "json", "yaml", "sh", "xml", "rs", "py", "js", "md", "sql", "html", "css",
        ] {
            assert!(
                syntaxes.find_syntax_by_extension(ext).is_some(),
                "no grammar of its own for .{ext}",
            );
        }

        // These syntect does not know, and they are the most edited over SSH: they have
        // to fall into an approximation, never into plain text.
        for ext in ["ini", "conf", "cfg", "env", "service", "toml", "ts"] {
            let name =
                fallback_grammar(ext).unwrap_or_else(|| panic!("no approximation for .{ext}"));
            assert!(
                syntaxes.find_syntax_by_name(name).is_some(),
                "the approximation for .{ext} points to {name}, which does not exist",
            );
        }
    }

    /// The two built-in themes the editor chooses do exist.
    #[test]
    fn both_themes_are_present() {
        let themes = ThemeSet::load_defaults();
        assert!(themes.themes.contains_key("base16-ocean.dark"));
        assert!(themes.themes.contains_key("InspiredGitHub"));
    }
}
