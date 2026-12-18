//! Tradução de tecla para os bytes que o terminal remoto espera.
//!
//! O Slint entrega o texto da tecla, e para as especiais entrega um ponto de
//! código da área de uso privado — seta para cima é `U+F700`, não uma sequência
//! de escape. Mandar isso cru produz o `?` que aparece no shell: o servidor
//! recebe UTF-8 de um caractere que não significa nada para ele.
//!
//! Combinações com Ctrl já chegam resolvidas. Transformá-las de novo foi o que
//! gerou lixo no lugar do `^C`: aplicar "letra menos 64" sobre um `U+0003` que
//! já era o caractere de controle dá 195, que inicia uma sequência UTF-8.

/// Códigos que o Slint usa para as teclas sem texto.
mod key {
    pub const BACKSPACE: char = '\u{0008}';
    pub const TAB: char = '\u{0009}';
    pub const RETURN: char = '\u{000a}';
    pub const ESCAPE: char = '\u{001b}';
    pub const BACKTAB: char = '\u{0019}';
    pub const DELETE: char = '\u{007f}';
    pub const UP: char = '\u{F700}';
    pub const DOWN: char = '\u{F701}';
    pub const LEFT: char = '\u{F702}';
    pub const RIGHT: char = '\u{F703}';
    pub const INSERT: char = '\u{F727}';
    pub const HOME: char = '\u{F729}';
    pub const END: char = '\u{F72B}';
    pub const PAGE_UP: char = '\u{F72C}';
    pub const PAGE_DOWN: char = '\u{F72D}';
    /// F1 é o primeiro; as demais vêm em sequência.
    pub const F1: char = '\u{F704}';
}

/// Os bytes a enviar pelo canal.
///
/// Devolve vazio quando a tecla não produz nada — um modificador sozinho, por
/// exemplo.
pub fn encode(text: &str, ctrl: bool, alt: bool) -> Vec<u8> {
    let Some(first) = text.chars().next() else {
        return Vec::new();
    };

    // Teclas especiais viram sequência ANSI. O terminal remoto não entende
    // outra coisa, e é isso que faz as setas andarem no histórico.
    if let Some(sequence) = special(first) {
        return with_alt(sequence.as_bytes().to_vec(), alt);
    }

    // Ctrl+letra: o Slint já entrega o caractere de controle na maioria dos
    // sistemas. Só traduzimos quando ainda veio a letra.
    if ctrl {
        if (first as u32) < 0x20 {
            return with_alt(text.as_bytes().to_vec(), alt);
        }
        if let Some(code) = control_code(first) {
            return with_alt(vec![code], alt);
        }
    }

    with_alt(text.as_bytes().to_vec(), alt)
}

/// A sequência de escape de uma tecla especial.
fn special(key: char) -> Option<&'static str> {
    Some(match key {
        key::UP => "\x1b[A",
        key::DOWN => "\x1b[B",
        key::RIGHT => "\x1b[C",
        key::LEFT => "\x1b[D",
        key::HOME => "\x1b[H",
        key::END => "\x1b[F",
        key::INSERT => "\x1b[2~",
        key::DELETE => "\x1b[3~",
        key::PAGE_UP => "\x1b[5~",
        key::PAGE_DOWN => "\x1b[6~",
        // Backspace manda DEL, não BS: é o que o OpenSSH e o readline esperam,
        // e mandar BS faz a tecla não apagar nada em muitos shells.
        key::BACKSPACE => "\x7f",
        key::TAB => "\t",
        key::RETURN => "\r",
        key::ESCAPE => "\x1b",
        key::BACKTAB => "\x1b[Z",
        other => return function_key(other),
    })
}

/// F1 a F12.
fn function_key(key: char) -> Option<&'static str> {
    let index = (key as u32).checked_sub(key::F1 as u32)?;
    Some(match index {
        0 => "\x1bOP",
        1 => "\x1bOQ",
        2 => "\x1bOR",
        3 => "\x1bOS",
        4 => "\x1b[15~",
        5 => "\x1b[17~",
        6 => "\x1b[18~",
        7 => "\x1b[19~",
        8 => "\x1b[20~",
        9 => "\x1b[21~",
        10 => "\x1b[23~",
        11 => "\x1b[24~",
        _ => return None,
    })
}

/// O caractere de controle de uma letra: Ctrl+A é 1, Ctrl+C é 3.
fn control_code(key: char) -> Option<u8> {
    let upper = key.to_ascii_uppercase();
    match upper {
        'A'..='Z' => Some(upper as u8 - b'A' + 1),
        '[' => Some(27),
        '\\' => Some(28),
        ']' => Some(29),
        ' ' => Some(0),
        _ => None,
    }
}

/// Alt é ESC antes da sequência, que é como o terminal o transmite.
fn with_alt(mut bytes: Vec<u8>, alt: bool) -> Vec<u8> {
    if alt && !bytes.is_empty() {
        let mut out = Vec::with_capacity(bytes.len() + 1);
        out.push(0x1b);
        out.append(&mut bytes);
        return out;
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(encode("a", false, false), b"a");
        assert_eq!(encode("ç", false, false), "ç".as_bytes());
    }

    /// As setas viram sequencia ANSI, nao o ponto de codigo privado do Slint.
    ///
    /// Mandar `U+F700` cru era o que fazia o shell mostrar `?` e nao andar no
    /// historico.
    #[test]
    fn arrows_become_ansi_sequences() {
        assert_eq!(encode("\u{F700}", false, false), b"\x1b[A");
        assert_eq!(encode("\u{F701}", false, false), b"\x1b[B");
        assert_eq!(encode("\u{F703}", false, false), b"\x1b[C");
        assert_eq!(encode("\u{F702}", false, false), b"\x1b[D");
    }

    /// Ctrl+C que JA chegou resolvido nao pode ser transformado de novo.
    ///
    /// Era o defeito do lixo na tela: "letra menos 64" sobre um `U+0003` da
    /// 195, que inicia uma sequencia UTF-8 e sai como dois caracteres de
    /// substituicao.
    #[test]
    fn an_already_resolved_control_char_is_not_touched() {
        assert_eq!(encode("\u{3}", true, false), vec![3]);
        assert_eq!(encode("\u{1}", true, false), vec![1]);
    }

    /// Ctrl+letra que chegou como letra vira o codigo de controle.
    #[test]
    fn ctrl_with_a_letter_becomes_a_control_code() {
        assert_eq!(encode("c", true, false), vec![3]);
        assert_eq!(encode("C", true, false), vec![3]);
        assert_eq!(encode("a", true, false), vec![1]);
        assert_eq!(encode("d", true, false), vec![4]);
    }

    /// Alt poe ESC na frente.
    #[test]
    fn alt_prefixes_escape() {
        assert_eq!(encode("b", false, true), vec![0x1b, b'b']);
        assert_eq!(encode("\u{F702}", false, true), b"\x1b\x1b[D");
    }

    /// Backspace manda DEL: BS nao apaga nada em muitos shells.
    #[test]
    fn backspace_sends_del() {
        assert_eq!(encode("\u{0008}", false, false), vec![0x7f]);
    }

    #[test]
    fn enter_and_tab_send_what_the_shell_expects() {
        assert_eq!(encode("\u{000a}", false, false), b"\r");
        assert_eq!(encode("\u{0009}", false, false), b"\t");
    }

    #[test]
    fn function_keys_are_mapped() {
        assert_eq!(encode("\u{F704}", false, false), b"\x1bOP");
        assert_eq!(encode("\u{F70F}", false, false), b"\x1b[24~");
    }

    /// Tecla sem texto nao manda nada: um modificador sozinho nao e entrada.
    #[test]
    fn an_empty_key_sends_nothing() {
        assert!(encode("", false, false).is_empty());
        assert!(encode("", true, true).is_empty());
    }
}

/// O que uma tecla faz além de virar bytes.
///
/// Copiar e colar não podem ser bytes: a área de transferência é do sistema,
/// não da sessão.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Mandar estes bytes pelo canal.
    Send(Vec<u8>),
    /// Copiar a seleção.
    Copy,
    /// Colar o que está na área de transferência.
    Paste,
    /// Nada a fazer.
    Ignore,
}

/// Decide entre atalho do aplicativo e entrada para o shell.
///
/// `Ctrl+C` NÃO copia: no terminal ele interrompe o processo, e roubá-lo
/// deixaria o usuário sem como matar um comando. Copiar e colar usam
/// `Ctrl+Shift+C` e `Ctrl+Shift+V`, que é o que todo emulador faz pelo mesmo
/// motivo. `Shift+Insert` cola também, por ser o atalho tradicional do X.
pub fn resolve(text: &str, ctrl: bool, alt: bool, shift: bool) -> Action {
    let Some(first) = text.chars().next() else {
        return Action::Ignore;
    };

    if ctrl && shift {
        match first.to_ascii_uppercase() {
            'C' => return Action::Copy,
            'V' => return Action::Paste,
            // O Slint pode entregar o caractere de controle já resolvido:
            // Ctrl+Shift+C chega como U+0003 com shift ligado.
            '\u{3}' => return Action::Copy,
            '\u{16}' => return Action::Paste,
            _ => {}
        }
    }

    if shift && first == key::INSERT {
        return Action::Paste;
    }

    let bytes = encode(text, ctrl, alt);
    if bytes.is_empty() {
        Action::Ignore
    } else {
        Action::Send(bytes)
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    /// Ctrl+C sozinho interrompe, e nao copia: roubar essa tecla deixaria o
    /// usuario sem como matar um comando travado.
    #[test]
    fn ctrl_c_still_interrupts() {
        assert_eq!(resolve("c", true, false, false), Action::Send(vec![3]));
        assert_eq!(resolve("\u{3}", true, false, false), Action::Send(vec![3]));
    }

    #[test]
    fn ctrl_shift_c_and_v_are_copy_and_paste() {
        assert_eq!(resolve("C", true, false, true), Action::Copy);
        assert_eq!(resolve("V", true, false, true), Action::Paste);
        assert_eq!(resolve("\u{3}", true, false, true), Action::Copy);
        assert_eq!(resolve("\u{16}", true, false, true), Action::Paste);
    }

    /// Shift+Insert cola: e o atalho tradicional, e muita gente so conhece ele.
    #[test]
    fn shift_insert_pastes() {
        assert_eq!(resolve("\u{F727}", false, false, true), Action::Paste);
    }

    /// Setas e texto comum seguem para o shell mesmo com shift.
    #[test]
    fn ordinary_keys_still_reach_the_shell() {
        assert_eq!(
            resolve("A", false, false, true),
            Action::Send(b"A".to_vec())
        );
        assert_eq!(
            resolve("\u{F700}", false, false, false),
            Action::Send(b"\x1b[A".to_vec())
        );
    }

    #[test]
    fn a_modifier_alone_does_nothing() {
        assert_eq!(resolve("", true, false, true), Action::Ignore);
    }
}
