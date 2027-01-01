//! The phone's entry point.
//!
//! Everything a computer finds by itself and a phone has to be told: where
//! data lives, where a download lands, and which activity opens the browser.
//! After that it is the same `ui::run` as on a computer, with
//! `ui/mobile.slint` in place of `ui/main.slint`.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Where the startup trace is written, if the platform gave a place for it.
static TRACE: OnceLock<PathBuf> = OnceLock::new();

/// Appends one line to the startup trace.
///
/// A phone that dies before the first frame says nothing: there is no window
/// to put the reason in, `eprintln!` goes nowhere until the backend has
/// redirected it, and reading `logcat` needs a cable the person may not have.
/// The trace goes to the EXTERNAL files directory on purpose — that one a
/// file manager can open, at `Android/data/<package>/files/startup.log`,
/// while the internal one is unreachable without root.
///
/// It carries steps and failures, never a secret: the master password and
/// everything derived from it stay out of it by construction.
fn trace(line: &str) {
    let Some(dir) = TRACE.get() else {
        return;
    };
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("startup.log"))
    {
        let _ = writeln!(file, "{line}");
    }
}

/// Android starts here. `cdylib` plus this name is the whole contract.
///
/// The data directory comes FIRST, before anything can open a vault: on a
/// phone there is no system default to fall back on, and both the registry
/// and the secret store refuse to guess one.
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let external = app.external_data_path();
    if let Some(dir) = &external {
        if std::fs::create_dir_all(dir).is_ok() {
            // A run starts from nothing, so the file always describes THIS
            // launch and never a mix of two.
            let _ = std::fs::remove_file(dir.join("startup.log"));
            let _ = TRACE.set(dir.clone());
        }
    }
    trace("android_main: entered");

    // A panic here unwinds out of the native entry point and the process is
    // gone with no message at all, which looks exactly like the window never
    // opening. The hook writes it down before that happens.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        trace(&format!("PANIC: {info}"));
        previous(info);
    }));

    let data = app.internal_data_path().unwrap_or_default();
    trace(&format!("data directory: {}", data.display()));
    crate::libs::vault::registry::init_dir(data.clone());
    crate::libs::secret_store::init_dir(data.clone());
    // The folder a file manager can open; without a card, the private one, so
    // a download fails to be found rather than to be written.
    crate::ui::init_downloads(external.unwrap_or(data).join("Downloads"));
    crate::libs::open_url::init(app.vm_as_ptr(), app.activity_as_ptr());

    trace("slint::android::init");
    if let Err(error) = slint::android::init(app) {
        trace(&format!("the Android backend did not start: {error}"));
        return;
    }
    trace("backend started");
    match crate::ui::run() {
        Ok(()) => trace("the event loop ended"),
        Err(error) => trace(&format!("the application did not open: {error:#}")),
    }
    // The activity is gone and the process would stay, holding a platform that
    // cannot be set twice: the next launch would open on it and die. Ending
    // here makes every launch the first one.
    std::process::exit(0);
}
