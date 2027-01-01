//! The phone's entry point, and the one screen behind it.
//!
//! Proof of life, deliberately: it opens a vault and counts the connections.
//! What that answers, and the CI cannot, is whether Argon2 at 256 MiB is
//! bearable on a phone, whether the vault writes inside the app's sandbox,
//! and whether Slint draws there at all. The real interface — one block at a
//! time, with a switcher — is the work after this.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::libs::vault::{VaultManager, VaultRegistry};

slint::include_modules!();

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
    if let Some(dir) = app.external_data_path() {
        if std::fs::create_dir_all(&dir).is_ok() {
            // A run starts from nothing, so the file always describes THIS
            // launch and never a mix of two.
            let _ = std::fs::remove_file(dir.join("startup.log"));
            let _ = TRACE.set(dir);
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
    crate::libs::secret_store::init_dir(data);

    trace("slint::android::init");
    if let Err(error) = slint::android::init(app) {
        trace(&format!("the Android backend did not start: {error}"));
        return;
    }
    trace("backend started");
    match show() {
        Ok(()) => trace("the event loop ended"),
        Err(error) => trace(&format!("the window did not open: {error}")),
    }
}
fn show() -> Result<(), slint::PlatformError> {
    trace("creating the window");
    let window = MobileWindow::new()?;
    trace("window created");
    let steps: Rc<VecModel<SharedString>> = Rc::new(VecModel::default());
    window.set_steps(ModelRc::from(steps.clone()));

    match VaultRegistry::new() {
        Ok(registry) => {
            let path = registry
                .selected_path()
                .map(|path| path.display().to_string());
            steps.push(match path {
                Ok(path) => format!("Vault directory: {path}").into(),
                Err(error) => format!("No vault selected: {error}").into(),
            });
            window.set_vault_state("Type the master password to open the vault.".into());
        }
        Err(error) => {
            window.set_vault_state(format!("The data directory failed: {error}").into());
        }
    }

    let handle = window.as_weak();
    let noted = steps.clone();
    window.on_unlock_requested(move |password| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        unlock(&window, &noted, password.as_str());
        // The field is cleared whatever happened: a master password left on
        // screen is a master password over somebody's shoulder.
        window.set_password(SharedString::new());
    });

    window.run()
}

/// Opens the vault and reports what it cost.
///
/// The seconds are the number worth knowing. 256 MiB and three passes were
/// measured at 505 ms on a desktop; a phone is slower, and if it turns out to
/// be slow enough to punish the person, that is a parameter decision and not
/// something to discover after shipping.
fn unlock(window: &MobileWindow, steps: &Rc<VecModel<SharedString>>, password: &str) {
    let registry = match VaultRegistry::new() {
        Ok(registry) => registry,
        Err(error) => return note(steps, format!("No registry: {error}")),
    };
    let path = match registry.selected_path() {
        Ok(path) => path,
        Err(error) => return note(steps, format!("No vault: {error}")),
    };
    let mut vault = match VaultManager::open_at(path) {
        Ok(vault) => vault,
        Err(error) => return note(steps, format!("The vault did not open: {error}")),
    };

    let started = Instant::now();
    // `unwrap_or(false)`: a state that cannot be read is treated as a vault
    // not created yet, which is the path that destroys nothing — `init`
    // fails on top of a vault that already exists.
    let initialized = vault
        .status()
        .map(|status| status.initialized)
        .unwrap_or(false);
    let opened = if initialized {
        vault.unlock(password.to_string())
    } else {
        // A fresh install has no vault yet; this is also the first write, so
        // it proves the sandbox is writable.
        vault.init(password.to_string())
    };
    let seconds = started.elapsed().as_secs_f32();

    match opened {
        // `Ok(_)`: both answer the `VaultStatus`, which does not matter here —
        // what matters is that they opened, and how long they took.
        Ok(_) => {
            window.set_unlock_seconds(format!("Argon2 took {seconds:.1} s").into());
            match vault.connections_list() {
                Ok(list) => {
                    window.set_connections(list.len() as i32);
                    note(steps, "Vault open.".to_string());
                }
                Err(error) => note(steps, format!("The connections did not read: {error}")),
            }
        }
        Err(error) => note(steps, format!("It did not open: {error}")),
    }
}

fn note(steps: &Rc<VecModel<SharedString>>, line: String) {
    trace(&line);
    steps.push(line.into());
}
