use super::secret::SecretString;
use serde::{Deserialize, Serialize};

/// Até onde um endereço vale. A ordem define o formato binário de
/// `site_logins.bin`: variantes novas entram no fim.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SiteMatch {
    /// `exemplo.com` vale também em `conta.exemplo.com`.
    #[default]
    BaseDomain,
    /// Só o endereço exato, com a porta.
    Host,
    /// Guardado para consulta; nunca oferecido a um site.
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SiteUri {
    /// Origem normalizada, `https://exemplo.com`. Sem caminho nem consulta:
    /// não ajudam a comparar e às vezes carregam segredo.
    pub uri: String,
    #[serde(default)]
    pub matching: SiteMatch,
}

/// Um login de site.
///
/// O formato em disco é posicional, então o conjunto de campos fecha aqui.
/// `favorite` ainda não tem tela: já nasce na struct porque acrescentá-lo
/// depois invalidaria os arquivos existentes. Dado que surgir
/// mais tarde, como chave de acesso, vai para outro `.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub struct SiteLogin {
    pub id: String,
    pub title: String,
    pub username: String,
    pub password: SecretString,
    pub totp: SecretString,
    pub notes: SecretString,
    pub uris: Vec<SiteUri>,
    pub favorite: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// O que a lista mostra. Sem segredo nenhum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteLoginSummary {
    pub id: String,
    pub title: String,
    pub username: String,
    pub uris: Vec<SiteUri>,
    pub has_totp: bool,
}

/// Conteúdo de `site_logins.bin`. Arquivo próprio, como o das notas, para não
/// mexer no layout posicional de `profile.bin`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SiteLoginsBinPayload {
    pub version: u32,
    pub logins: Vec<SiteLogin>,
}
