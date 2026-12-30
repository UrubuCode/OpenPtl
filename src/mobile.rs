//! The phone's entry point, and the one screen behind it.
//!
//! Proof of life, deliberately: it opens a vault and counts the connections.
//! What that answers, and the CI cannot, is whether Argon2 at 256 MiB is
//! bearable on a phone, whether the vault writes inside the app's sandbox,
//! and whether Slint draws there at all. The real interface — one block at a
//! time, with a switcher — is the work after this.

use std::rc::Rc;
use std::time::Instant;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::libs::vault::{VaultManager, VaultRegistry};

slint::include_modules!();

/// Android starts here. `cdylib` plus this name is the whole contract.
///
/// The data directory comes FIRST, before anything can open a vault: on a
/// phone there is no system default to fall back on, and both the registry
/// and the secret store refuse to guess one.
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let data = app.internal_data_path().unwrap_or_default();
    crate::libs::vault::registry::init_dir(data.clone());
    crate::libs::secret_store::init_dir(data);

    if let Err(error) = slint::android::init(app) {
        // Nothing can be drawn to say this, so it goes where `adb logcat`
        // will find it.
        eprintln!("openptl: the Android backend did not start: {error}");
        return;
    }
    if let Err(error) = show() {
        eprintln!("openptl: the window did not open: {error}");
    }
}

fn show() -> Result<(), slint::PlatformError> {
    let window = MobileWindow::new()?;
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
    steps.push(line.into());
}
