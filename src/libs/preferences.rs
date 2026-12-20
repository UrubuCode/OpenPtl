//! Preferências da interface que valem antes de o cofre abrir.
//!
//! Fora do cofre de propósito. O tema precisa estar certo **na tela de
//! destravar**, e lá a chave ainda não existe — guardá-lo junto dos ajustes
//! faria o produto piscar escuro e depois claro a cada abertura.
//!
//! Também fora de `AppSettings`: o formato local é posicional, e um campo a
//! mais ali invalidaria todo cofre existente. É a mesma razão que levou
//! `auto_sync.bin` e `sync_target.bin` a terem arquivo próprio.
//!
//! Em texto simples, e não cifrado como aqueles: qual tema alguém escolheu
//! não diz nada sobre o cofre, e cifrar exigiria a chave que ainda não temos.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::constants::PREFERENCES_FILE_NAME;
use crate::libs::shortcuts::Binding;

/// O tema escolhido.
///
/// `System` é o padrão: seguir o sistema é o que o usuário já configurou uma
/// vez, e o produto não tem motivo para discordar sem ser perguntado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemePreference {
    /// O nome que a interface usa. Um texto, e não um enum repetido do lado
    /// do Slint: são três valores, e dois enums a manter em sincronia custam
    /// mais do que a comparação de string que eles evitariam.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "dark" => Self::Dark,
            "light" => Self::Light,
            _ => Self::System,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub theme: ThemePreference,
    /// Só o que o usuário trocou. Guardar os padrões também congelaria
    /// escolhas que ele nunca fez: mudar um padrão depois não chegaria a
    /// quem já abriu o aplicativo uma vez.
    #[serde(default)]
    pub shortcuts: BTreeMap<String, Binding>,
    /// O editor que o duplo clique usa. Vazio e o embutido.
    ///
    /// Guardado por id e nao por caminho: o executavel muda de lugar numa
    /// atualizacao do editor, e um caminho gravado apontaria para o nada.
    #[serde(default)]
    pub editor: String,
    /// Longest the vault may stay open on THIS machine, in minutes.
    ///
    /// Lives here and not in the vault because it is a property of the
    /// computer, not of the data: the laptop in a cafe and the desktop at
    /// home deserve different ceilings even when they sync the same vault.
    ///
    /// Zero means no ceiling, for whoever wants the old behaviour back.
    #[serde(default = "default_standby_lock_minutes")]
    pub standby_lock_minutes: u32,
    /// Which language the interface speaks. Empty means follow the machine.
    ///
    /// Outside the vault for the reason the theme is: the unlock screen has
    /// to be in the right language, and there is no key yet when it is drawn.
    #[serde(default)]
    pub language: String,
}

/// Two hours. Long enough to not interrupt a work session, short enough
/// that a forgotten machine does not stay open overnight.
fn default_standby_lock_minutes() -> u32 {
    120
}

fn path() -> Option<PathBuf> {
    // Um ensaio não lê nem troca a escolha do usuário.
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("OPENPTL_E2E_DIR") {
        return Some(PathBuf::from(dir).join(PREFERENCES_FILE_NAME));
    }
    let dirs = directories::ProjectDirs::from("com", "urubucode", "openptl")?;
    Some(dirs.config_dir().join(PREFERENCES_FILE_NAME))
}

/// Lê as preferências. Arquivo ausente, ilegível ou corrompido vale o padrão:
/// é só aparência, e recusar-se a abrir por causa dela seria desproporcional.
pub fn load() -> Preferences {
    let Some(path) = path() else {
        return Preferences::default();
    };

    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save(preferences: &Preferences) -> anyhow::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    fs::write(path, serde_json::to_vec_pretty(preferences)?)?;
    Ok(())
}

/// Grava só o tema, preservando o resto.
///
/// Existe para que nenhum chamador monte um `Preferences` do zero: montar um
/// e gravar apagaria os atalhos que o outro acabou de escrever. Ler, mudar o
/// campo e gravar é a única forma correta enquanto for um arquivo só.
pub fn set_theme(theme: ThemePreference) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.theme = theme;
    save(&preferences)
}

/// Grava só os atalhos trocados, preservando o resto.
pub fn set_shortcuts(shortcuts: BTreeMap<String, Binding>) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.shortcuts = shortcuts;
    save(&preferences)
}

/// Grava só o editor escolhido, preservando o resto.
pub fn set_editor(editor: String) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.editor = editor;
    save(&preferences)
}

pub fn set_standby_lock_minutes(minutes: u32) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.standby_lock_minutes = minutes;
    save(&preferences)
}

/// Writes only the chosen language, preserving the rest.
pub fn set_language(language: String) -> anyhow::Result<()> {
    let mut preferences = load();
    preferences.language = language;
    save(&preferences)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_to_follow_the_system() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
        assert_eq!(Preferences::default().theme.as_str(), "system");
    }

    /// Valor desconhecido vira "seguir o sistema", e nao erro: um arquivo
    /// escrito por uma versao futura nao pode impedir a aplicacao de abrir.
    #[test]
    fn an_unknown_theme_falls_back_to_the_system() {
        assert_eq!(ThemePreference::parse("dark"), ThemePreference::Dark);
        assert_eq!(ThemePreference::parse("light"), ThemePreference::Light);
        assert_eq!(ThemePreference::parse("sepia"), ThemePreference::System);
        assert_eq!(ThemePreference::parse(""), ThemePreference::System);
    }

    #[test]
    fn the_name_survives_a_round_trip() {
        for theme in [
            ThemePreference::System,
            ThemePreference::Dark,
            ThemePreference::Light,
        ] {
            assert_eq!(ThemePreference::parse(theme.as_str()), theme);
        }
    }
}
