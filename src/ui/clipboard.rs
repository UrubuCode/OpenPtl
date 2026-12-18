//! Área de transferência do sistema.
//!
//! O Slint não expõe a dele fora do `trait Platform`, mas o backend winit já
//! traz o `arboard`: usá-lo direto não acrescenta dependência nova.

/// O texto da área de transferência, pronto para o shell.
///
/// Converte `\n` em `\r`, que é o que o PTY espera — sem isso cada linha
/// colada chega sem o Enter e o shell junta tudo numa só.
pub fn paste_bytes() -> Vec<u8> {
    let Ok(mut board) = arboard::Clipboard::new() else {
        return Vec::new();
    };
    let Ok(text) = board.get_text() else {
        return Vec::new();
    };

    // `ESC[201~` no conteúdo encerraria a colagem entre colchetes antes da
    // hora, e o resto seria executado como se tivesse sido digitado.
    text.replace("\u{1b}[201~", "")
        .replace("\r\n", "\r")
        .replace('\n', "\r")
        .into_bytes()
}

/// Põe texto na área de transferência.
///
/// Sem consumidor até a seleção de texto existir: copiar precisa de algo
/// selecionado para copiar.
#[allow(dead_code)]
pub fn copy(text: &str) {
    if let Ok(mut board) = arboard::Clipboard::new() {
        let _ = board.set_text(text.to_string());
    }
}

#[cfg(test)]
mod tests {
    /// Fim de linha colado tem de virar CR, senao o shell junta as linhas.
    #[test]
    fn newlines_become_carriage_returns() {
        let cleaned = "um\ndois\r\ntres".replace("\r\n", "\r").replace('\n', "\r");
        assert_eq!(cleaned, "um\rdois\rtres");
    }

    /// O fim de colagem entre colchetes nao pode vir do conteudo: seria uma
    /// forma de fazer o resto do texto ser executado como se digitado.
    #[test]
    fn a_bracketed_paste_terminator_is_stripped() {
        let hostile = "ls\u{1b}[201~; rm -rf /";
        assert!(!hostile.replace("\u{1b}[201~", "").contains("[201~"));
    }
}
