//! The system clipboard.
//!
//! Slint does not expose its own outside `trait Platform`, but the winit backend
//! already brings `arboard`: using it directly adds no new dependency.
//!
//! `arboard` has no Android backend. What Slint does have there is a
//! `TextInput` that copies and pastes, so on a phone the window keeps one out
//! of sight and lends its clipboard (`clipboard-copy` and `clipboard-paste` in
//! `ui/mobile.slint`). Calls come from the interface thread, like the window.

/// The system refused the text, usually because another program holds the
/// clipboard at that moment.
#[derive(Debug)]
pub struct Refused;

#[cfg(phone)]
thread_local! {
    static WINDOW: std::cell::RefCell<Option<slint::Weak<super::AppWindow>>> =
        const { std::cell::RefCell::new(None) };
}

/// Says which window lends its clipboard. Nothing to lend on a computer.
pub fn bind(window: &super::AppWindow) {
    #[cfg(phone)]
    WINDOW.with(|slot| {
        *slot.borrow_mut() = Some(slint::ComponentHandle::as_weak(window));
    });
    #[cfg(not(phone))]
    let _ = window;
}

#[cfg(phone)]
fn lender() -> Option<super::AppWindow> {
    WINDOW.with(|slot| slot.borrow().as_ref().and_then(slint::Weak::upgrade))
}

/// The clipboard text, ready for the shell.
///
/// Converts `\n` to `\r`, which is what the PTY expects — without it each pasted
/// line arrives without the Enter and the shell joins everything into one.
pub fn paste_bytes() -> Vec<u8> {
    read_text()
        .map(|text| for_shell(&text))
        .unwrap_or_default()
}

/// Text on its way to a shell as a paste, wherever it came from.
pub fn for_shell(text: &str) -> Vec<u8> {
    scrub_paste(text).into_bytes()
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
#[cfg(not(phone))]
pub fn try_copy(text: &str) -> Result<(), Refused> {
    arboard::Clipboard::new()
        .and_then(|mut board| board.set_text(text.to_string()))
        .map_err(|_| Refused)
}

/// See above. The phone's clipboard has no lock another program can hold, so
/// the only failure is having no window to borrow it from.
#[cfg(phone)]
pub fn try_copy(text: &str) -> Result<(), Refused> {
    lender().ok_or(Refused)?.invoke_clipboard_copy(text.into());
    Ok(())
}

/// The clipboard text exactly as it is: no line-break conversion and no shell
/// protection, which is what `paste_bytes` adds for a terminal. `None` when the
/// clipboard holds no text or cannot be read.
#[cfg(not(phone))]
pub fn read_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

#[cfg(phone)]
pub fn read_text() -> Option<String> {
    let text = lender()?.invoke_clipboard_paste();
    (!text.is_empty()).then(|| text.to_string())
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
