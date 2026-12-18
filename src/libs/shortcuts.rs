//! Atalhos de teclado: quais existem, o que fazem e que teclas os disparam.
//!
//! Uma tabela só, em Rust, para a tela de Controles e para quem executa
//! lerem a mesma coisa. Duas listas divergiriam no primeiro atalho novo, e a
//! tela passaria a prometer tecla que não faz nada.
//!
//! As combinações ficam em `preferences.json`, fora do cofre, pela mesma
//! razão do tema: valem antes de destravar.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// O que um atalho faz.
///
/// Os do painel só disparam quando ninguém mais quis a tecla — ver
/// `ui/main.slint`. Os do terminal são resolvidos antes de os bytes irem para
/// o servidor, porque lá a tecla é conteúdo.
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

    pub fn label(self) -> &'static str {
        match self {
            Self::NewConnection => "Nova conexao",
            Self::NewTab => "Nova aba",
            Self::TidyBlocks => "Organizar blocos",
            Self::CloseBlock => "Fechar o bloco ativo",
            Self::OpenSettings => "Abrir as configuracoes",
            Self::LockVault => "Trancar o cofre",
            Self::TerminalCopy => "Copiar",
            Self::TerminalPaste => "Colar",
        }
    }

    /// Onde o atalho vale. O terminal é um escopo à parte porque lá quase
    /// toda tecla pertence ao servidor.
    pub fn scope(self) -> &'static str {
        match self {
            Self::TerminalCopy | Self::TerminalPaste => "Terminal",
            _ => "Painel",
        }
    }

    pub fn default_binding(self) -> Binding {
        match self {
            Self::NewConnection => Binding::ctrl("N"),
            Self::NewTab => Binding::ctrl("T"),
            Self::TidyBlocks => Binding::ctrl("L"),
            Self::CloseBlock => Binding::ctrl("W"),
            Self::OpenSettings => Binding::ctrl(","),
            // Trancar leva Shift: e destrutivo para o trabalho em curso, e
            // um Ctrl+L de dedo torto nao pode derrubar as sessoes.
            Self::LockVault => Binding::ctrl_shift("L"),
            // No terminal, Ctrl+C e Ctrl+V pertencem ao servidor: interromper
            // e o que todo mundo espera de Ctrl+C num shell. Por isso o Shift.
            Self::TerminalCopy => Binding::ctrl_shift("C"),
            Self::TerminalPaste => Binding::ctrl_shift("V"),
        }
    }
}

/// Uma combinação de teclas.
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

    /// Como a combinação se escreve na tela.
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

    /// Monta a combinação a partir do que o Slint entregou.
    ///
    /// Devolve `None` para tecla sozinha: um atalho sem modificador roubaria
    /// a letra de qualquer campo de texto. Também para a tecla que é só um
    /// modificador, que chega sozinha enquanto o usuário ainda está montando
    /// a combinação.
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

/// O nome da tecla, sem os modificadores.
///
/// Com Ctrl segurado o Slint pode entregar a letra **já resolvida** como
/// caractere de controle: Ctrl+N chega como U+000E. Sem desfazer isso, um
/// atalho gravado como "N" nunca mais casaria com a tecla N.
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

/// As combinações em vigor: as padrão, com as que o usuário trocou por cima.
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

/// Qual atalho daquele escopo a tecla dispara.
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

    /// O Slint entrega Ctrl+N como U+000E. Sem desfazer isso, o atalho
    /// gravado como "N" nunca mais casaria com a tecla que o gravou.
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

    /// Sem modificador nao ha atalho: a letra pertence ao campo de texto.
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

    /// Ctrl+C no terminal e do servidor; copiar leva Shift.
    #[test]
    fn interrupting_the_shell_is_not_stolen_by_copy() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(
            resolve(&bindings, "Terminal", "c", true, false, false),
            None
        );
        assert_eq!(
            resolve(&bindings, "Terminal", "C", true, true, false),
            Some(Shortcut::TerminalCopy)
        );
    }

    /// O escopo separa: um atalho do painel nao responde no terminal.
    #[test]
    fn a_scope_only_answers_for_itself() {
        let bindings = effective(&BTreeMap::new());
        assert_eq!(
            resolve(&bindings, "Painel", "t", true, false, false),
            Some(Shortcut::NewTab)
        );
        assert_eq!(
            resolve(&bindings, "Terminal", "t", true, false, false),
            None
        );
    }

    #[test]
    fn a_custom_binding_replaces_the_default() {
        let mut custom = BTreeMap::new();
        custom.insert("new-tab".to_string(), Binding::ctrl_shift("T"));

        let bindings = effective(&custom);
        assert_eq!(resolve(&bindings, "Painel", "t", true, false, false), None);
        assert_eq!(
            resolve(&bindings, "Painel", "T", true, true, false),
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
