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

    scrub_paste(&text).into_bytes()
}

/// Removes what could end a bracketed paste early.
///
/// `ESC[201~` in the content would end it ahead of time, and the rest would be
/// executed as if it had been typed. One pass is not enough: removing the
/// marker out of `ESC[20ESC[201~1~` leaves a new one behind, so it repeats until
/// nothing is left to remove.
fn scrub_paste(text: &str) -> String {
    let mut text = text.to_owned();
    while text.contains("\u{1b}[201~") {
        text = text.replace("\u{1b}[201~", "");
    }
    text.replace("\r\n", "\r").replace('\n', "\r")
}

/// Puts text on the clipboard.
///
/// Serves the explorer's "copy path" and the terminal selection.
///
/// This one lets the write fail silently. Anything that destroys the original
/// after copying it (the editor's cut) must use [`try_copy`] instead.
pub fn copy(text: &str) {
    let _ = try_copy(text);
}

/// Puts text on the clipboard and says whether it got there. On Windows the
/// clipboard cannot be opened while another program holds it.
pub fn try_copy(text: &str) -> Result<(), arboard::Error> {
    arboard::Clipboard::new()?.set_text(text.to_string())
}

/// The clipboard text exactly as it is: no line-break conversion and no shell
/// protection, which is what `paste_bytes` adds for a terminal. `None` when the
/// clipboard holds no text or cannot be read.
pub fn read_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

#[cfg(test)]
mod tests {
    use super::scrub_paste;

    /// A pasted line end has to become CR, otherwise the shell joins the lines.
    #[test]
    fn newlines_become_carriage_returns() {
        let cleaned = scrub_paste("um\ndois\r\ntres");
        assert_eq!(cleaned, "um\rdois\rtres");
    }

    /// The end of bracketed paste cannot come from the content: it would be a way
    /// to make the rest of the text run as if typed.
    #[test]
    fn a_bracketed_paste_terminator_is_stripped() {
        assert!(!scrub_paste("ls\u{1b}[201~; rm -rf /").contains("[201~"));
    }

    /// Removing the marker must not assemble another one from the pieces around it.
    #[test]
    fn a_terminator_rebuilt_by_the_removal_is_stripped_too() {
        let nested = "\u{1b}[20\u{1b}[201~1~; rm -rf /";
        assert!(!scrub_paste(nested).contains("\u{1b}[201~"));
    }
}
