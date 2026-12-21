//! Taking files dragged in from Explorer (Windows), with the pointer position.
//!
//! winit's `WindowEvent::DroppedFile` carries no position, and winit already
//! owns the one drop target a window may have (`RegisterDragDrop` in its window
//! creation, on unless the window asks otherwise). So once the window exists
//! this takes the registration over: `RevokeDragDrop`, then our own
//! `IDropTarget`, whose `DragEnter`, `DragOver` and `Drop` all carry a `POINTL`.
//! Slint ignores file drops entirely, so nothing is lost by replacing winit's.
//!
//! The held files are turned into the same gesture the pane-to-pane drag uses
//! (`FileDragStore`, marked `external`): Slint finds the pane and the folder
//! row under the pointer, Rust words what a release would do. All of this
//! runs on the interface thread, because OLE delivers drop calls to the thread
//! that registered, through its message loop.
//!
//! Only files with a real path are taken (`CF_HDROP`). A virtual file (one
//! opened straight out of a zip, an attachment) has no path and the cursor
//! says no. Everywhere but Windows the module is empty and the upload button
//! remains the way in.

use std::sync::Arc;

use super::AppWindow;
use crate::backend::Backend;

#[cfg(not(windows))]
pub fn register(_: &AppWindow, _: Arc<Backend>) {}

/// How many items the pointer is carrying, for the sentence.
#[cfg(not(windows))]
pub fn held_count() -> usize {
    0
}

#[cfg(windows)]
pub use native::{held_count, register};

#[cfg(windows)]
mod native {
    use std::cell::RefCell;
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    use slint::ComponentHandle;
    use windows::core::implement;
    use windows::Win32::Foundation::{HWND, POINT, POINTL};
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::Ole::{
        IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
        CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
    };
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    use super::*;
    use crate::lang;
    use crate::ui::FileDragStore;

    thread_local! {
        /// What the pointer is carrying right now.
        static HELD: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    pub fn held_count() -> usize {
        HELD.with(|held| held.borrow().len())
    }

    /// Replaces winit's drop target on the window, once it exists.
    pub fn register(window: &AppWindow, backend: Arc<Backend>) {
        let handle = window.as_weak();
        let task = slint::spawn_local(async move {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let Ok(native) = window.window().winit_window().await else {
                return;
            };
            let Some(hwnd) = hwnd_of(&native) else {
                return;
            };
            let target: IDropTarget = Target {
                window: handle,
                backend,
                hwnd,
            }
            .into();
            // SAFETY: `hwnd` is this window's own handle, valid while the window
            // lives; `target` is a COM object the system keeps a reference to.
            unsafe {
                // winit registered its own target; only one is allowed per window.
                let _ = RevokeDragDrop(hwnd);
                if let Err(error) = RegisterDragDrop(hwnd, &target) {
                    eprintln!("openptl: file drops from Explorer are unavailable: {error}");
                }
            }
        });
        // The task runs to completion on the event loop; nothing to await.
        drop(task);
    }

    fn hwnd_of(native: &slint::winit_030::winit::window::Window) -> Option<HWND> {
        match native.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut c_void)),
            _ => None,
        }
    }

    #[implement(IDropTarget)]
    struct Target {
        window: slint::Weak<AppWindow>,
        backend: Arc<Backend>,
        hwnd: HWND,
    }

    impl Target {
        /// Puts the pointer into the gesture, starting it when it is the first.
        fn hover(&self, point: &POINTL) {
            let Some(window) = self.window.upgrade() else {
                return;
            };
            let mut client = POINT {
                x: point.x,
                y: point.y,
            };
            // SAFETY: `client` is a local; the window handle is ours.
            unsafe {
                let _ = ScreenToClient(self.hwnd, &mut client);
            }
            let scale = window.window().scale_factor().max(0.1);
            let store = window.global::<FileDragStore>();
            if !store.get_active() {
                let (name, kind) = HELD.with(|held| describe(&held.borrow()));
                store.set_source_session(Default::default());
                store.set_source_path(Default::default());
                store.set_source_is_dir(false);
                store.set_source_name(name.into());
                store.set_source_kind(kind.into());
                store.set_over_session(Default::default());
                store.set_over_folder(Default::default());
                store.set_external(true);
                store.set_active(true);
            }
            store.set_x(client.x as f32 / scale);
            store.set_y(client.y as f32 / scale);
        }

        /// The cursor: a copy where a pane would take it, a "no" elsewhere.
        fn effect(&self, effect: *mut DROPEFFECT) {
            let accepts = !HELD.with(|held| held.borrow().is_empty())
                && !crate::ui::os_drag::dragging_out()
                && self.window.upgrade().is_some_and(|window| {
                    !window
                        .global::<FileDragStore>()
                        .get_over_session()
                        .is_empty()
                });
            // SAFETY: the system passes a valid pointer for the call's duration.
            unsafe {
                *effect = if accepts {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
            }
        }

        fn end(&self) {
            HELD.with(|held| held.borrow_mut().clear());
            if let Some(window) = self.window.upgrade() {
                window.global::<FileDragStore>().invoke_cancel();
            }
        }
    }

    impl IDropTarget_Impl for Target_Impl {
        fn DragEnter(
            &self,
            data: windows_core::Ref<IDataObject>,
            _keys: MODIFIERKEYS_FLAGS,
            point: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> windows_core::Result<()> {
            // A file of ours being dragged out must not land back on ourselves.
            let paths = if crate::ui::os_drag::dragging_out() {
                Vec::new()
            } else {
                data.as_ref().map(read_paths).unwrap_or_default()
            };
            HELD.with(|held| *held.borrow_mut() = paths);
            if held_count() > 0 {
                self.hover(point);
            }
            self.effect(effect);
            Ok(())
        }

        fn DragOver(
            &self,
            _keys: MODIFIERKEYS_FLAGS,
            point: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> windows_core::Result<()> {
            if held_count() > 0 {
                self.hover(point);
            }
            self.effect(effect);
            Ok(())
        }

        fn DragLeave(&self) -> windows_core::Result<()> {
            self.end();
            Ok(())
        }

        fn Drop(
            &self,
            _data: windows_core::Ref<IDataObject>,
            _keys: MODIFIERKEYS_FLAGS,
            point: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> windows_core::Result<()> {
            if held_count() > 0 {
                self.hover(point);
            }
            self.effect(effect);
            // SAFETY: valid for the call.
            let accepted = unsafe { *effect } == DROPEFFECT_COPY;
            let items = HELD.with(|held| std::mem::take(&mut *held.borrow_mut()));
            if let (true, Some(window)) = (accepted, self.window.upgrade()) {
                land(&window, Arc::clone(&self.backend), items);
            }
            self.end();
            Ok(())
        }
    }

    /// Hands the files to the pane under the pointer.
    fn land(window: &AppWindow, backend: Arc<Backend>, items: Vec<PathBuf>) {
        let store = window.global::<FileDragStore>();
        let over = store.get_over_session().to_string();
        let target = store.get_target_folder().to_string();
        let pane = crate::ui::files_state::path_of(&over);
        match crate::ui::files_upload::target_dir(&target, &pane) {
            Some(dir) => crate::ui::files_upload::begin(window, backend, &over, dir, items),
            None => crate::ui::files_ops::report(
                window,
                &over,
                lang::tr("This folder is not listed yet"),
            ),
        }
    }

    /// The chip's name and icon kind for what is held.
    fn describe(items: &[PathBuf]) -> (String, String) {
        let name_of = |path: &PathBuf| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        match items {
            [one] if one.is_dir() => (name_of(one), "folder".into()),
            [one] => {
                let name = name_of(one);
                let kind = crate::libs::file_kind::classify(&name).to_string();
                (name, kind)
            }
            many => (
                lang::tr_args("{} items", &[&many.len().to_string()]),
                "folder".into(),
            ),
        }
    }

    /// The paths of the files in a dropped data object. Empty when it holds
    /// none (text, a virtual file).
    fn read_paths(data: &IDataObject) -> Vec<PathBuf> {
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        // SAFETY: the format is a local; the medium is released below; the
        // `HDROP` is only read while the medium is alive.
        unsafe {
            if data.QueryGetData(&format).is_err() {
                return Vec::new();
            }
            let Ok(mut medium) = data.GetData(&format) else {
                return Vec::new();
            };
            let drop = HDROP(medium.u.hGlobal.0);
            let count = DragQueryFileW(drop, u32::MAX, None);
            let mut paths = Vec::with_capacity(count as usize);
            for index in 0..count {
                let length = DragQueryFileW(drop, index, None) as usize;
                let mut buffer = vec![0u16; length + 1];
                let written = DragQueryFileW(drop, index, Some(&mut buffer)) as usize;
                paths.push(PathBuf::from(OsString::from_wide(&buffer[..written])));
            }
            ReleaseStgMedium(&mut medium);
            paths
        }
    }
}
