//! SSH sessions flow: connect, confirm host, keyboard and size.
//!
//! Writes only to the `SessionStore`. The product rule is here, in plain sight:
//! an unknown host does NOT connect — the interface shows the fingerprint and
//! waits for confirmation, and only then does the key go to the vault and the
//! connection is tried again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{
    AppWindow, BlockKind, GaugeRow, HostChallenge, Section, SessionRow, SessionStore, ShellStore,
};
use crate::backend::Backend;
use crate::lang;
use crate::libs::known_hosts::TrustedHost;

/// A redraw notice is already on its way to the interface thread. Output
/// notices arrive per chunk of bytes; the interface only needs to know that
/// there is something new, not how many times it was told.
static NOTICE_QUEUED: AtomicBool = AtomicBool::new(false);

/// The host waiting for confirmation, and which session asked for it.
///
/// Kept in Rust and not in the global: the presented key is not presentation
/// data, and the interface only needs the fingerprint.
#[derive(Default)]
struct PendingHost {
    session_id: String,
    host: Option<TrustedHost>,
}

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let pending: Arc<Mutex<PendingHost>> = Arc::new(Mutex::new(PendingHost::default()));

    // The output arrives in a runtime task; Slint can only be touched in its
    // own event loop. `upgrade_in_event_loop` is the bridge CLAUDE.md says to
    // use, and `as_weak` avoids the cycle that would leak the window.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot_for_redraw = Arc::clone(&pending);
    backend.on_terminal_output(move || {
        // Notices that arrive before the interface thread gets to this one are the
        // same news: one run reads the state as it is by then.
        if NOTICE_QUEUED.swap(true, Ordering::AcqRel) {
            return;
        }
        let facade = Arc::clone(&facade);
        let slot_for_redraw = Arc::clone(&slot_for_redraw);
        let _ = handle.upgrade_in_event_loop(move |window| {
            NOTICE_QUEUED.store(false, Ordering::Release);
            refresh_terminal(&window, &facade, &slot_for_redraw);
            // Detached windows show the SAME session: the notice is a single one
            // and has to reach all of them, otherwise the detached one opens and
            // freezes.
            super::detach_flow::refresh(&window, &facade);
            super::files_flow::refresh(&window, &facade);
            super::workspace_rows::refresh_platforms(&window);
            // The surface paints on its own frame; this only marks it, and
            // paints at once when a key is waiting for its echo.
            super::terminal_surface_flow::on_output();
        });
    });

    bind_gauges(window, &backend);
    super::terminal_surface_flow::bind(window, Arc::clone(&backend));
    super::terminal_view_flow::bind(window, Arc::clone(&backend));

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<SessionStore>()
        .on_connect_requested(move |profile_id| {
            if let Some(window) = handle.upgrade() {
                start_session(&window, &facade, &profile_id, Way::Shell);
            }
        });

    // "Open files" is a DIFFERENT request, not the same with another label:
    // the same profile usually supports SSH and SFTP, and only the click says
    // which one the user wants. Having both call `connect-requested` threw the
    // choice away and always opened a terminal.
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<SessionStore>()
        .on_browse_requested(move |profile_id| {
            if let Some(window) = handle.upgrade() {
                start_session(&window, &facade, &profile_id, Way::Files);
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window
        .global::<SessionStore>()
        .on_connect_both_requested(move |profile_id| {
            if let Some(window) = handle.upgrade() {
                start_session(&window, &facade, &profile_id, Way::Both);
            }
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_challenge_accepted(move || {
            let Some(window) = handle.upgrade() else {
                return;
            };
            let store = window.global::<SessionStore>();

            let (session_id, host) = match slot.lock() {
                Ok(mut pending) => (pending.session_id.clone(), pending.host.take()),
                Err(_) => return,
            };
            let Some(host) = host else {
                return;
            };

            store.set_challenge(HostChallenge::default());

            if let Err(error) = facade.trust_host(&host) {
                store.set_status_message(
                    lang::tr_args("Could not save the host: {}", &[&error]).into(),
                );
                return;
            }

            // Saves and tries again, in the same block: now the key is in the
            // vault and the verifier recognizes it.
            facade.session_retry(&session_id);
            super::connect_flow::publish(&window, &facade);
        });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    let slot = Arc::clone(&pending);
    window
        .global::<SessionStore>()
        .on_challenge_rejected(move || {
            if let Ok(mut pending) = slot.lock() {
                facade.session_refuse_host(&std::mem::take(&mut *pending).session_id);
            }
            if let Some(window) = handle.upgrade() {
                let store = window.global::<SessionStore>();
                store.set_challenge(HostChallenge::default());
            }
        });

    let facade = Arc::clone(&backend);
    window.global::<SessionStore>().on_terminal_input_sent(
        move |session, text, ctrl, alt, shift| {
            // The block names its own session: where a key goes is decided by
            // the block that received it, never by what opened last.
            if session.is_empty() {
                return;
            }

            send_key(&facade, &session, &text, ctrl, alt, shift);
        },
    );

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    window.global::<SessionStore>().on_closed(move |id| {
        facade.session_close(&id);
        if let Some(window) = handle.upgrade() {
            super::files_state::forget(&window, &id);
            super::terminal_surface_flow::forget(&id);
            refresh_rows(&window, &facade);
        }
    });

    window.global::<SessionStore>().on_selected(move |id| {
        let _ = id;
    });

    refresh_rows(window, &backend);
}

pub(super) fn refresh_rows(window: &AppWindow, backend: &Backend) {
    let rows: Vec<SessionRow> = backend
        .session_rows()
        .into_iter()
        .map(|(id, profile_id, label, connected_at)| SessionRow {
            id: id.into(),
            profile_id: profile_id.into(),
            kind: "ssh".into(),
            label: label.into(),
            connected_at: connected_at.into(),
        })
        .collect();

    window
        .global::<SessionStore>()
        .set_rows(ModelRc::new(VecModel::from(rows)));
}

/// Publishes what arrived from the background: connection steps and the host
/// waiting for confirmation. The grid is not here: the surface reads it itself.
fn refresh_terminal(window: &AppWindow, backend: &Backend, pending: &Mutex<PendingHost>) {
    super::connect_flow::publish(window, backend);

    // A host waiting for confirmation arrives here: the async task queues it
    // and signals, and it is at this point, already in the event loop, that
    // the modal can be opened.
    if let Some((session_id, detail)) = backend.take_pending_challenge() {
        let store = window.global::<SessionStore>();

        // The presented key stays in Rust, not in the global: the interface
        // only needs the fingerprint, and the key is what will be written if
        // the user accepts.
        if let Ok(mut slot) = pending.lock() {
            slot.session_id = session_id.clone();
            slot.host = Some(detail.presented.clone());
        }
        store.set_challenge(HostChallenge {
            active: true,
            id: session_id.into(),
            host: detail.host.clone().into(),
            port: detail.port.to_string().into(),
            key_type: detail.key_type.clone().into(),
            fingerprint: detail.fingerprint.clone().into(),
            changed: detail.changed,
            known_fingerprint: detail.known_fingerprint.clone().unwrap_or_default().into(),
        });
    }

    let session = window.global::<SessionStore>().get_active().to_string();
    if session.is_empty() {
        return;
    }

    // While there is no grid the connection view covers the block; the status
    // is what the status line of the window shows.
    if let Some(status) = backend.session_status(&session) {
        window
            .global::<SessionStore>()
            .set_status_message(status.into());
    }
}

/// Resolves the key between an application shortcut and input for the shell.
pub(super) fn send_key(
    backend: &Backend,
    session: &str,
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
) {
    use crate::libs::shortcuts::Shortcut;
    use crate::libs::terminal_keys::{encode, local_action, LocalAction};
    use crate::libs::terminal_pointer::Pointer;

    // A modifier being pressed is not a key. Slint reports it as one, inside
    // the control range, so letting it through made Ctrl alone fire a
    // shortcut and would send a byte to the shell besides.
    if crate::libs::shortcuts::is_modifier_key(text) {
        return;
    }

    // Application shortcuts first: a terminal-form shortcut or Alt+digit
    // must not reach the shell as well.
    if super::shortcuts_flow::terminal_app_key(text, ctrl, shift, alt) {
        return;
    }

    // The configured shortcut comes first: if the user changed "paste" to
    // another key, theirs is the one that counts, not the factory combination
    // that was built into the key translator.
    match super::shortcuts_flow::terminal_action(text, ctrl, shift, alt) {
        Some(Shortcut::TerminalPaste) => return paste(backend, session),
        Some(Shortcut::TerminalCopy) => {
            if let Some(text) = backend.terminal_pointer(session, Pointer::Copy) {
                super::clipboard::copy(&text);
            }
            return;
        }
        _ => {}
    }

    // The traditional clipboard keys (Shift+Insert, Ctrl+Insert) and
    // Shift+PageUp/Down stay out of the shortcut table: they are habits from
    // X and xterm, and offering them for redefinition would offer the chance
    // to lose them. `terminal_keys` decides, as xterm.js does.
    let mode = backend.terminal_key_mode(session);
    match local_action(text, ctrl, alt, shift, mode) {
        Some(LocalAction::Paste) => return paste(backend, session),
        Some(LocalAction::Copy) => {
            if let Some(text) = backend.terminal_pointer(session, Pointer::Copy) {
                super::clipboard::copy(&text);
            }
            return;
        }
        Some(LocalAction::ScrollPage { up }) => {
            return backend.terminal_scroll_page(session, up);
        }
        None => {}
    }

    let bytes = encode(text, ctrl, alt, shift, mode);
    if !bytes.is_empty() {
        // Typing returns to the live screen, as every terminal does.
        backend.terminal_pointer(session, Pointer::Bottom);
        // The echo of this key is painted the moment it arrives.
        super::terminal_surface_flow::typed(session);
        backend.session_send(session, bytes);
    }
}

/// Pastes the clipboard content into the session.
pub(super) fn paste(backend: &Backend, session: &str) {
    let bytes = super::clipboard::paste_bytes();
    if !bytes.is_empty() {
        backend.session_paste(session, bytes);
    }
}

/// Opens a session and the block that shows it.
///
/// The block opens NOW, with the session in "connecting", and the handshake
/// goes on in the background: doing it here froze the window for as many
/// seconds as the connection took, and the user saw nothing happen and did
/// not know whether the click registered.
/// What a click on a connection asks for.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Shell,
    Files,
    /// A shell and a file pane on the same session.
    Both,
}

fn start_session(window: &AppWindow, backend: &Backend, profile_id: &str, way: Way) {
    let browse_only = way == Way::Files;
    let store = window.global::<SessionStore>();

    match backend.session_open(profile_id, browse_only) {
        Ok(id) => {
            store.set_active(id.clone().into());
            store.set_status_message(SharedString::new());

            let label = backend
                .connection(profile_id)
                .map(|profile| format!("{}@{}", profile.username, profile.host))
                .unwrap_or_else(|_| lang::tr("Session"));

            let kind = block_kind(backend, profile_id, way);
            let name = super::workspace_flow::connection_name(backend, profile_id);
            super::workspace_flow::open_session_block(window, &id, &label, profile_id, &name, kind);
            window
                .global::<ShellStore>()
                .set_section(Section::Workspace);
            super::connect_flow::publish(window, backend);
            refresh_rows(window, backend);
        }
        Err(error) => {
            store.set_status_message(format!("{error}").into());
        }
    }
}

/// The block a click opens.
///
/// "Both" only makes a combined block when the connection really has a shell
/// AND files: asked of an SSH-only profile it is a plain terminal, and of an
/// SFTP-only one a plain file block, never a pane that cannot work.
fn block_kind(backend: &Backend, profile_id: &str, way: Way) -> BlockKind {
    use crate::libs::protocols::{has_files, has_shell};

    let protocols = backend
        .connection(profile_id)
        .map(|profile| profile.protocols)
        .unwrap_or_default();
    match way {
        Way::Files => BlockKind::Files,
        _ if backend.profile_is_browsing(profile_id) => BlockKind::Files,
        Way::Both if has_shell(&protocols) && has_files(&protocols) => BlockKind::Combined,
        _ => BlockKind::Terminal,
    }
}

/// Publishes the server strips whenever one changes.
///
/// Its own notice and not the terminal's: that one fires on every byte of
/// output, and a strip changes once every few seconds at most.
fn bind_gauges(window: &AppWindow, backend: &Arc<Backend>) {
    let handle = window.as_weak();
    let facade = Arc::clone(backend);
    backend.on_gauges_changed(move || {
        let facade = Arc::clone(&facade);
        let _ = handle.upgrade_in_event_loop(move |window| {
            let rows: Vec<GaugeRow> = facade.gauges().iter().map(to_gauge_row).collect();
            window
                .global::<SessionStore>()
                .set_gauges(ModelRc::new(VecModel::from(rows)));
        });
    });
}

/// `-1` and an empty text are how the interface spells "not read".
fn to_gauge_row(view: &crate::backend::GaugeView) -> GaugeRow {
    let percent = |value: Option<f32>| value.unwrap_or(-1.0);
    let history = |points: &[f32]| ModelRc::new(VecModel::from(points.to_vec()));
    GaugeRow {
        session: view.session.as_str().into(),
        cpu: percent(view.cpu),
        memory: percent(view.memory),
        swap: percent(view.swap),
        disk: percent(view.disk),
        load: view
            .load
            .map(|load| format!("{load:.2}"))
            .unwrap_or_default()
            .into(),
        uptime: view
            .uptime_seconds
            .map(crate::backend::format_uptime)
            .unwrap_or_default()
            .into(),
        cpu_history: history(&view.cpu_history),
        memory_history: history(&view.memory_history),
    }
}
