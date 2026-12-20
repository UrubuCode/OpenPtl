//! Checking, downloading and opening the update installer.
//!
//! The download is only accepted after the minisign signature checks out, and
//! the installation itself is always an explicit click: nothing installs
//! itself.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use slint::{ComponentHandle, SharedString};

use super::{AppWindow, UpdateStore};
use crate::backend::Backend;
use crate::lang;
use crate::libs::updater::Channel;

thread_local! {
    /// Installer already downloaded and verified in this session, if any.
    static DOWNLOADED: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    refresh_channel(window, &backend);

    let handle = window.as_weak();
    let checking = Arc::clone(&backend);
    store(window).on_check_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        store(&window).set_status(lang::tr("Looking…").into());

        let deliver = handle.clone();
        checking.update_check(checking.update_channel(), move |outcome| {
            let _ = deliver.upgrade_in_event_loop(move |window| match outcome {
                Ok(availability) if availability.available => store(&window).set_status(
                    lang::tr_args(
                        "Version {} available. Installed: {}.",
                        &[&availability.latest, &availability.current],
                    )
                    .into(),
                ),
                Ok(availability) => store(&window).set_status(
                    lang::tr_args("You are already on version {}.", &[&availability.current])
                        .into(),
                ),
                Err(error) => store(&window).set_status(format!("{error}").into()),
            });
        });
    });

    let handle = window.as_weak();
    let downloading = Arc::clone(&backend);
    store(window).on_download_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        store(&window).set_status(lang::tr("Downloading and checking the signature…").into());
        store(&window).set_ready(false);

        let deliver = handle.clone();
        downloading.update_download(downloading.update_channel(), move |outcome| {
            let _ = deliver.upgrade_in_event_loop(move |window| match outcome {
                Ok(path) => {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default();
                    DOWNLOADED.with(|slot| *slot.borrow_mut() = Some(path));
                    store(&window).set_status(
                        lang::tr_args("Signature verified. {} is ready to install.", &[&name])
                            .into(),
                    );
                    store(&window).set_ready(true);
                }
                Err(error) => {
                    DOWNLOADED.with(|slot| *slot.borrow_mut() = None);
                    store(&window).set_ready(false);
                    store(&window).set_status(format!("{error}").into());
                }
            });
        });
    });

    let handle = window.as_weak();
    let installing = Arc::clone(&backend);
    store(window).on_install_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let Some(path) = DOWNLOADED.with(|slot| slot.borrow().clone()) else {
            store(&window).set_status(lang::tr("Download the update before installing.").into());
            return;
        };

        match installing.update_open(&path) {
            Ok(()) => store(&window)
                .set_status(lang::tr("Installer opened. Finish the installation there.").into()),
            Err(error) => store(&window).set_status(format!("{error}").into()),
        }
    });

    let handle = window.as_weak();
    store(window).on_channel_changed(move |canary| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let channel = if canary {
            Channel::Canary
        } else {
            Channel::Stable
        };

        match backend.set_update_channel(channel) {
            Ok(()) => {
                // Switching channel invalidates what was downloaded from the previous channel.
                DOWNLOADED.with(|slot| *slot.borrow_mut() = None);
                store(&window).set_ready(false);
                store(&window).set_status(SharedString::new());
                refresh_channel(&window, &backend);
            }
            Err(error) => store(&window).set_status(format!("{error}").into()),
        }
    });
}

fn refresh_channel(window: &AppWindow, backend: &Backend) {
    store(window).set_canary(backend.update_channel() == Channel::Canary);
}

/// The global is borrowed from the window: it cannot be stored or moved into
/// a closure, so every use obtains it again.
fn store(window: &AppWindow) -> UpdateStore<'_> {
    window.global::<UpdateStore>()
}
