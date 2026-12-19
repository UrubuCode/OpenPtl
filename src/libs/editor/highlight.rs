//! Realce de sintaxe, do syntect para os atributos do `cosmic-text`.
//!
//! Escrito à mão porque o `SyntaxEditor` do cosmic-text liga o syntect com as
//! features padrão, que trazem o Oniguruma — biblioteca C. Aqui o syntect
//! entra com `regex-fancy`, que é Rust puro, e a tradução de estilo para
//! `AttrsList` fica por nossa conta.

use cosmic_text::{Attrs, AttrsList, Buffer, Color, Family, FontSystem, Shaping, Style, Weight};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

/// As cores que o editor usa fora do realce.
#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color,
    pub text: Color,
    pub cursor: Color,
    pub selection: Color,
    pub selected_text: Color,
}

/// Decide a cor de cada trecho de cada linha.
pub struct Highlighter {
    syntaxes: SyntaxSet,
    themes: ThemeSet,
    /// Qual tema usar. Trocado quando o produto troca de claro para escuro.
    dark: bool,
}

impl Highlighter {
    pub fn new() -> Self {
        Self {
            // Os conjuntos embutidos cobrem o que se edita por SSH: conf,
            // ini, json, yaml, shell, e as linguagens comuns. Carregar
            // gramáticas de disco seria uma pasta a distribuir.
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
        // Dois temas embutidos, um para cada fundo: o realce claro sobre
        // fundo escuro perde contraste nos comentários, que é justamente o
        // que já é discreto de propósito.
        if self.dark {
            "base16-ocean.dark"
        } else {
            "InspiredGitHub"
        }
    }

    /// Aplica o realce ao buffer inteiro.
    ///
    /// Linha a linha, com o estado do parser atravessando: um comentário de
    /// bloco aberto numa linha pinta as seguintes, e reiniciar o parser a
    /// cada linha perderia exatamente isso.
    pub fn apply(&mut self, path: &str, buffer: &mut Buffer, fonts: &mut FontSystem) {
        let syntax = self
            // `find_syntax_for_file` ABRE o caminho no disco LOCAL quando a
            // extensao nao basta. O caminho vem do servidor: no Windows um
            // `//atacante/share` viraria um caminho UNC, e abri-lo dispara
            // autenticacao SMB — o hash da conta sai da maquina. Aqui so se
            // olha o nome, nunca o disco.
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

            // O syntect espera a quebra de linha para fechar o que a linha
            // abre; o buffer guarda as linhas sem ela.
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
            // Sem isto a linha mantém a forma antiga e as cores novas não
            // chegam à tela.
            line.reset_shaping();
        }

        buffer.shape_until_scroll(fonts, false);
        let _ = Shaping::Advanced;
    }
}

/// Traduz um estilo do syntect para atributos do cosmic-text.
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

/// Gramática aproximada para extensões que o syntect não conhece.
///
/// Justamente as mais editadas por SSH ficam de fora dos conjuntos
/// embutidos: `ini`, `conf`, `cfg`, `env`, `service`, `toml`. Todas são
/// `chave = valor` com `#` de comentário, que é o que "Java Properties"
/// descreve — não é a gramática certa, é a mais próxima, e colore comentário,
/// chave e valor, que é o que importa aqui.
///
/// `ts` cai em JavaScript pelo mesmo critério: TypeScript é JavaScript com
/// anotações, e o realce erra pouco.
///
/// Mapa explícito e não heurística: errar a gramática pinta o arquivo inteiro
/// de uma cor só, e é melhor cair em texto puro do que em algo errado.
fn fallback_grammar(ext: &str) -> Option<&'static str> {
    match ext {
        "ini" | "conf" | "cfg" | "env" | "service" | "socket" | "timer" | "toml" | "properties"
        | "repo" | "desktop" => Some("Java Properties"),
        "ts" | "tsx" | "mjs" | "cjs" | "jsx" => Some("JavaScript"),
        "bash" | "zsh" | "profile" | "bashrc" => Some("Bourne Again Shell (bash)"),
        _ => None,
    }
}
/// A extensão, para quando o nome inteiro não disser nada ao syntect.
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

    /// Um oculto sem extensao nao tem extensao: o ponto e parte do nome.
    #[test]
    fn a_leading_dot_is_not_an_extension() {
        assert_eq!(extension("/etc/nginx.conf"), "conf");
        assert_eq!(extension("/root/.bashrc"), "");
        assert_eq!(extension("/root/sem-ponto"), "");
        assert_eq!(extension("a.b.c"), "c");
    }

    /// O realce tem de achar gramatica para o que se edita por SSH.
    /// O que se edita por SSH precisa de realce, nem que seja aproximado.
    #[test]
    fn the_usual_remote_files_all_resolve_to_a_grammar() {
        let syntaxes = SyntaxSet::load_defaults_newlines();

        for ext in [
            "json", "yaml", "sh", "xml", "rs", "py", "js", "md", "sql", "html", "css",
        ] {
            assert!(
                syntaxes.find_syntax_by_extension(ext).is_some(),
                "sem gramatica propria para .{ext}",
            );
        }

        // Estas o syntect nao conhece, e sao as mais editadas por SSH: tem
        // de cair numa aproximacao, nunca em texto puro.
        for ext in ["ini", "conf", "cfg", "env", "service", "toml", "ts"] {
            let name =
                fallback_grammar(ext).unwrap_or_else(|| panic!("sem aproximacao para .{ext}"));
            assert!(
                syntaxes.find_syntax_by_name(name).is_some(),
                "a aproximacao de .{ext} aponta para {name}, que nao existe",
            );
        }
    }

    /// Os dois temas embutidos que o editor escolhe existem de fato.
    #[test]
    fn both_themes_are_present() {
        let themes = ThemeSet::load_defaults();
        assert!(themes.themes.contains_key("base16-ocean.dark"));
        assert!(themes.themes.contains_key("InspiredGitHub"));
    }
}
