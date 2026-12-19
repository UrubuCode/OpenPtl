//! Descobrir que sistema roda do outro lado de uma sessão SSH.
//!
//! Esta é a metade do SSH de `libs/platform`: aqui se obtém o texto bruto,
//! lá ele vira um id. Quando o RDP chegar, ele terá o seu próprio arquivo
//! fazendo a mesma coisa com o que o servidor dele anuncia, e nada do que
//! desenha a lista precisará mudar.

use std::time::Duration;

use crate::libs::cancel::CancelToken;
use crate::libs::platform;

use super::SshSession;

/// Quanto tempo esperar pela resposta.
///
/// Curto de propósito: é informação de enfeite. Se o servidor demorar mais
/// que isso para responder a um `cat`, não vale segurar nada por causa de um
/// ícone.
const LIMIT: Duration = Duration::from_secs(5);

/// O comando. Uma linha só, com três quedas.
///
/// `/etc/os-release` é o padrão e cobre praticamente todo Linux moderno.
/// `uname -s` pega os BSD e o macOS, que não têm aquele arquivo. E o
/// `ver` responde no Windows, onde o OpenSSH roda sobre o `cmd`.
const PROBE: &str = "cat /etc/os-release 2>/dev/null || uname -s 2>/dev/null || ver";

impl SshSession {
    /// O id da plataforma do servidor, ou vazio se não deu para saber.
    ///
    /// Nunca falha para quem chama: não saber o sistema é um resultado
    /// legítimo, e derrubar uma conexão que funciona por causa de um ícone
    /// seria desproporcional.
    pub async fn detect_platform(&self) -> String {
        let cancel = CancelToken::default();
        let Ok(output) = self.exec(PROBE, LIMIT, &cancel, |_, _| {}).await else {
            return String::new();
        };

        classify(&output.stdout.text())
    }
}

/// Traduz a resposta do comando num id da tabela.
fn classify(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    // O `os-release` é o caso comum e o mais específico: tentar primeiro.
    let found = platform::from_os_release(trimmed);
    if !found.is_empty() {
        return found.to_string();
    }

    let windows = platform::from_windows_version(trimmed);
    if !windows.is_empty() {
        return windows.to_string();
    }

    // Sobra o `uname -s`, que devolve uma palavra só.
    let word = trimmed
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    match word.as_str() {
        "darwin" => "macos".to_string(),
        "freebsd" => "freebsd".to_string(),
        "openbsd" => "openbsd".to_string(),
        "netbsd" => "netbsd".to_string(),
        "linux" => "linux".to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_os_release_wins_over_everything() {
        let text = "NAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"24.04\"";
        assert_eq!(classify(text), "ubuntu");
    }

    /// Os BSD e o macOS nao tem `/etc/os-release`: a queda e o `uname -s`.
    #[test]
    fn uname_covers_what_has_no_os_release() {
        assert_eq!(classify("Darwin"), "macos");
        assert_eq!(classify("FreeBSD\n"), "freebsd");
        assert_eq!(classify("OpenBSD"), "openbsd");
        assert_eq!(classify("Linux"), "linux");
    }

    /// No Windows o OpenSSH roda sobre o `cmd`, e quem responde e o `ver`.
    #[test]
    fn windows_answers_through_ver() {
        let text = "\nMicrosoft Windows [versao 10.0.22631.4317]\n";
        assert_eq!(classify(text), "windows-11");
    }

    /// Nao saber e um resultado legitimo, nao um erro.
    #[test]
    fn silence_is_not_a_platform() {
        assert_eq!(classify(""), "");
        assert_eq!(classify("   \n \n"), "");
        assert_eq!(classify("comando nao encontrado"), "");
    }
}
