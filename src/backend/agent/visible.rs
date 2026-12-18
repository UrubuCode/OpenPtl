//! Mostrar um comando sem nada escondido.

use std::fmt::Write as _;

/// O comando como ele é: o que não se vê vira texto, para ninguém aprovar uma
/// linha escondida ou escrita de trás para frente.
pub fn visible_command(command: &str) -> String {
    let mut shown = String::with_capacity(command.len());
    for letter in command.chars() {
        match letter {
            '\n' => shown.push_str("⏎\n"),
            ' ' => shown.push(' '),
            hidden if is_hidden(hidden) => {
                let _ = write!(shown, "‹U+{:04X}›", u32::from(hidden));
            }
            plain => shown.push(plain),
        }
    }
    shown
}

fn is_hidden(letter: char) -> bool {
    letter.is_control()
        || letter.is_whitespace()
        || matches!(letter,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_in_a_command_stays_hidden() {
        for (command, shown) in [
            ("ls -la /tmp # ação", "ls -la /tmp # ação"),
            ("echo a\nrm x", "echo a⏎\nrm x"),
            ("echo a\r\trm", "echo a‹U+000D›‹U+0009›rm"),
            ("a\u{202e}b\u{200b}c", "a‹U+202E›b‹U+200B›c"),
            ("a\u{a0}b\u{1b}[2K", "a‹U+00A0›b‹U+001B›[2K"),
        ] {
            assert_eq!(visible_command(command), shown);
        }
    }
}
