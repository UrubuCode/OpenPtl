//! Hands a LOCAL file to the operating system's drag and drop (Windows).
//!
//! `DoDragDrop` is the call every file manager makes when a file is dragged out
//! of its window. It takes a data object naming the files and a drop source
//! that says when the gesture ends. The data object is the shell's own, built
//! from a real path (`BHID_DataObject`), so every target Explorer understands
//! also understands this: no format is hand-written here.
//!
//! The call is MODAL: it runs its own message loop on the calling thread until
//! the button goes up or the person presses Escape. Nothing of ours runs in
//! the meantime except what the window procedure dispatches; the caller must
//! treat its own gesture state as finished BEFORE calling, and put the pointer
//! back afterwards, because the system took the button-up.

use std::cell::Cell;
use std::path::Path;

use windows::core::{implement, BOOL, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK,
};
use windows::Win32::System::Com::{IBindCtx, IDataObject};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, DROPEFFECT, DROPEFFECT_COPY,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName};

thread_local! {
    /// Our own drag is running, so our own drop target must not take it back.
    static OUT: Cell<bool> = const { Cell::new(false) };
}

/// Whether a drag of ours is in the system's hands right now.
pub fn dragging_out() -> bool {
    OUT.with(Cell::get)
}

/// Ends the drag on release or Escape and keeps the system's own cursors.
#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Whether the left button is down right now. A drag that starts with the
/// button already up would end at once, so the caller checks first.
pub fn left_button_down() -> bool {
    // SAFETY: a plain query of the keyboard state; no pointers involved.
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 }
}

/// Starts the system drag of one file and returns when it ends. `true` when it
/// was dropped somewhere, `false` when cancelled or it could not start.
///
/// Only COPY is offered: a "move" would ask us to delete a staged copy the
/// remote file does not depend on, and a remote file must never vanish
/// because a drop target misread the gesture.
pub fn drag_file(path: &Path) -> Result<bool, String> {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();

    // SAFETY: `wide` is NUL terminated and outlives the calls; every COM
    // object below is owned by a smart pointer that releases it on drop.
    unsafe {
        // The window system already initialised OLE for this thread; a second
        // call answers "already done" and a different mode is not our concern.
        let _ = OleInitialize(None);
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None::<&IBindCtx>)
                .map_err(|error| format!("shell item: {error}"))?;
        let data: IDataObject = item
            .BindToHandler(None::<&IBindCtx>, &BHID_DataObject)
            .map_err(|error| format!("data object: {error}"))?;
        let source: IDropSource = Source.into();
        let mut effect = DROPEFFECT(0);
        OUT.with(|flag| flag.set(true));
        let outcome = DoDragDrop(&data, &source, DROPEFFECT_COPY, &mut effect);
        OUT.with(|flag| flag.set(false));
        if outcome == DRAGDROP_S_DROP {
            Ok(effect.0 != 0)
        } else if outcome == DRAGDROP_S_CANCEL {
            Ok(false)
        } else {
            Err(format!("DoDragDrop: {outcome:?}"))
        }
    }
}
