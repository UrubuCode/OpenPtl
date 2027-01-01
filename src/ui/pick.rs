//! Choosing a file or a folder on THIS device.
//!
//! One module because there are two answers. On a computer it is the system's
//! dialog, modal and blocking on purpose: it is the person choosing, and the
//! heavy work only starts once they have. On Android `rfd` has no backend, and
//! the system's picker answers through an activity result that a
//! `NativeActivity` cannot receive without Java of its own.
//!
//! So there a download goes to the application's own folder, the one a file
//! manager can open, and choosing a file answers `None`, which every caller
//! already reads as "they changed their mind".

use std::path::PathBuf;

/// The kinds of file a dialog offers: a label and its extensions.
pub type Filter<'a> = (&'a str, &'a [&'a str]);

/// Whether this platform can ask for a file at all. The interface hides what
/// would open nothing.
pub const fn available() -> bool {
    !cfg!(target_os = "android")
}

#[cfg(not(target_os = "android"))]
pub fn file(title: &str, filter: Option<Filter>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if let Some((label, extensions)) = filter {
        dialog = dialog.add_filter(label, extensions);
    }
    dialog.pick_file()
}

#[cfg(not(target_os = "android"))]
pub fn folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

#[cfg(target_os = "android")]
pub fn file(_: &str, _: Option<Filter>) -> Option<PathBuf> {
    None
}

/// `Android/data/<package>/files/Downloads`.
#[cfg(target_os = "android")]
pub fn folder(_: &str) -> Option<PathBuf> {
    let dir = DOWNLOADS.get()?;
    std::fs::create_dir_all(dir).ok()?;
    Some(dir.clone())
}

#[cfg(target_os = "android")]
static DOWNLOADS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Says where a download lands. Called once, from `android_main`.
#[cfg(target_os = "android")]
pub fn init_downloads(dir: PathBuf) {
    let _ = DOWNLOADS.set(dir);
}
