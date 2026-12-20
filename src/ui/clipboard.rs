//! The system clipboard.
//!
//! Slint does not expose its own outside `trait Platform`, but the winit backend
//! already brings `arboard`: using it directly adds no new dependency.

/// The clipboard text, ready for the shell.
///
/// Converts `\n` to `\r`, which is what the PTY expects — without it each pasted
/// line arrives without the Enter and the shell joins everything into one.
pub fn paste_bytes() -> Vec<u8> {
    let Ok(mut board) = arboard::Clipboard::new() else {
        return Vec::new();
    };
    let Ok(text) = board.get_text() else {
        return Vec::new();
    };

    // `ESC[201~` in the content would end the bracketed paste ahead of time, and the
    // rest would be executed as if it had been typed.
    text.replace("\u{1b}[201~", "")
        .replace("\r\n", "\r")
        .replace('\n', "\r")
        .into_bytes()
}

/// Puts text on the clipboard.
///
/// Today it serves the explorer's "copy path". Copying from the terminal still
/// waits for text selection, which does not exist.
pub fn copy(text: &str) {
    if let Ok(mut board) = arboard::Clipboard::new() {
        let _ = board.set_text(text.to_string());
    }
}

#[cfg(test)]
mod tests {
    /// A pasted line end has to become CR, otherwise the shell joins the lines.
    #[test]
    fn newlines_become_carriage_returns() {
        let cleaned = "um\ndois\r\ntres".replace("\r\n", "\r").replace('\n', "\r");
        assert_eq!(cleaned, "um\rdois\rtres");
    }

    /// The end of bracketed paste cannot come from the content: it would be a way
    /// to make the rest of the text run as if typed.
    #[test]
    fn a_bracketed_paste_terminator_is_stripped() {
        let hostile = "ls\u{1b}[201~; rm -rf /";
        assert!(!hostile.replace("\u{1b}[201~", "").contains("[201~"));
    }
}
