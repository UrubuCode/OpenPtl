//! Texto secreto que é apagado da memória ao ser descartado.

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

/// Uma senha ou chave privada guardada no cofre.
///
/// O que isto resolve é estreito e vale dizer qual é: ao trancar o cofre, o
/// payload em memória é descartado, e sem zerar o buffer o segredo continua no
/// heap liberado até alguém reutilizar aquela memória. Um despejo de memória,
/// um arquivo de hibernação ou um dump de falha tirados DEPOIS do trancamento
/// ainda o continham.
///
/// O que isto NÃO resolve: enquanto o cofre está aberto o segredo precisa
/// existir em claro para ser usado, e as cópias que vão para a interface viram
/// `SharedString` do Slint, que não é zerável. A proteção contra quem lê a
/// memória do processo com o cofre aberto não existe, aqui nem em lugar nenhum.
///
/// `serde(transparent)` de propósito: no bincode posicional o valor é
/// codificado exatamente como a `String` que ele substitui, então trocar o tipo
/// não mexe no formato em disco.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Entrega o conteúdo. Nomeado assim para aparecer na revisão.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Nunca imprime o conteúdo, nem por engano num `{:?}` futuro.
impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() {
            f.write_str("SecretString(vazio)")
        } else {
            f.write_str("SecretString(<oculto>)")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_content() {
        let secret = SecretString::from("senha-secreta");
        let shown = format!("{:?}", secret);
        assert!(!shown.contains("senha-secreta"));
        assert!(shown.contains("<oculto>"));
    }

    /// O formato em disco não pode mudar: o bincode é posicional, e um tipo que
    /// serialize diferente invalidaria todos os cofres.
    #[test]
    fn it_serializes_exactly_like_the_string_it_replaces() {
        let config = bincode::config::standard();
        let como_texto = bincode::serde::encode_to_vec("abc".to_string(), config).expect("texto");
        let como_segredo =
            bincode::serde::encode_to_vec(SecretString::from("abc"), config).expect("segredo");
        assert_eq!(como_texto, como_segredo);

        let (voltou, _): (SecretString, _) =
            bincode::serde::decode_from_slice(&como_texto, config).expect("decode");
        assert_eq!(voltou.expose(), "abc");
    }
}
