//! The list of applications, and the editor the kinds share.
//!
//! One table for every kind, because they are the same thing: a program
//! holding a grant on this vault. The MCP bridge and the browser extension
//! differ in how they arrive — the bridge ships with OpenPtl and connects
//! straight away, the extension asks to be registered — and not in what
//! they may do, nor in how it is configured. So there is one list, one
//! editor, and one place where a permission is decided.

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{
    connections_flow, AppWindow, ApplicationGridRow, ApplicationRow, ApplicationsStore,
    ExtensionRow, ReleaseRow, ReleaseScope, ScopeGroupRow, ScopeRow, SelectOption,
};
use crate::backend::Backend;
use chrono::Utc;

use crate::lang::{tr, tr_n};
use crate::libs::models::{
    normalise_kind, AgentMode, AgentServer, App, AppServer, ExtensionEntry, Pinned,
    BUILTIN_MCP_KEY, KIND_BROWSER, KIND_MCP,
};
use crate::permissions::{self, Grant, Per};

/// The built-in bridge's row when it has never run.
///
/// It heads the list whether or not it has a key, because it ships with
/// OpenPtl: a person looking for "where do I allow the MCP bridge" must
/// find it before the bridge has ever been started, not after.
const BUILTIN_MCP_LABEL: &str = "MCP bridge";

pub fn bind(window: &AppWindow, backend: Arc<Backend>) {
    let store = window.global::<ApplicationsStore>();

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_edit_requested(move |key| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        open_editor(&window, &facade, key.as_str());
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_create_requested(move |kind| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        // Creating only ever makes the ENTRY. No key is invented here: the
        // application proves one when it first connects, and until then
        // the row says it has not.
        let kind = if kind.is_empty() {
            KIND_MCP.to_string()
        } else {
            kind.to_string()
        };
        if kind == KIND_MCP && builtin_exists(&facade) {
            // One bridge is the built-in one. A second row for it would be
            // two places to allow the same program.
            open_editor(&window, &facade, "");
            return;
        }
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_forget_requested(move |key| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let _ = facade.app_forget(key.as_str());
        window.global::<ApplicationsStore>().set_editor_open(false);
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_label_saved(move |key, label| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        edit(&facade, key.as_str(), |app| {
            app.label = label.to_string();
        });
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_scope_changed(move |key, scope, held| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        edit(&facade, key.as_str(), |app| {
            app.scopes.retain(|id| id != scope.as_str());
            if held {
                app.scopes.push(scope.to_string());
            }
        });
        open_editor(&window, &facade, key.as_str());
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_release_changed(move |key, connection, released, ask| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let pinned = pin_of(&facade, connection.as_str());
        edit(&facade, key.as_str(), |app| {
            app.servers
                .retain(|server| server.connection_id != connection.as_str());
            if released {
                app.servers.push(AppServer {
                    connection_id: connection.to_string(),
                    ask_every_command: ask,
                    // Empty means everything the grant allows: releasing is
                    // not the moment to narrow, it is the moment to let in.
                    scopes: Vec::new(),
                    pinned: pinned.clone(),
                });
            }
        });
        open_editor(&window, &facade, key.as_str());
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_group_changed(move |key, group, held| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        // The leaves that exist TODAY. Not the heading: a permission added
        // by a later version has to arrive off, or an update would widen a
        // grant nobody was asked about.
        let leaves = permissions::in_group(group.as_str());
        edit(&facade, key.as_str(), |app| {
            app.scopes.retain(|id| !leaves.contains(&id.as_str()));
            if held {
                app.scopes.extend(leaves.iter().map(|id| id.to_string()));
            }
        });
        open_editor(&window, &facade, key.as_str());
        refresh(&window, &facade);
    });

    store.on_install_copied(|command| super::clipboard::copy(command.as_str()));

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_enabled_toggled(move |key, on| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        edit(&facade, key.as_str(), |app| app.enabled = on);
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_window_chosen(move |key, hours| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let hours: i64 = hours.parse().unwrap_or(1);
        edit(&facade, key.as_str(), |app| {
            // Counted from NOW and not from when it was first allowed:
            // choosing "3 hours" means three hours from the moment the
            // person chose it, which is the only reading that matches
            // what the words say.
            app.allowed_until = if hours == 0 {
                0
            } else {
                Utc::now().timestamp() + hours * 3600
            };
        });
        open_editor(&window, &facade, key.as_str());
        refresh(&window, &facade);
    });
    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_release_scope_changed(move |key, connection, scope, allowed| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let narrowable = narrowable_of(&facade, key.as_str());
        edit(&facade, key.as_str(), |app| {
            let Some(server) = app
                .servers
                .iter_mut()
                .find(|server| server.connection_id == connection.as_str())
            else {
                return;
            };
            // An empty row means "everything the grant allows". The first
            // time one is turned off it has to become explicit, or the
            // absence would keep meaning everything.
            if server.scopes.is_empty() {
                server.scopes = narrowable.clone();
            }
            server.scopes.retain(|id| id != scope.as_str());
            if allowed {
                server.scopes.push(scope.to_string());
            }
        });
        open_editor(&window, &facade, key.as_str());
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_catalogue_requested(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<ApplicationsStore>();
        // The published list is a nicety, never a requirement: with no
        // network the built-in entries are still here, and those are
        // the only part OpenPtl can promise anyway.
        let published = facade.extensions_published().unwrap_or_default();
        store.set_extensions(ModelRc::new(VecModel::from(catalogue(&published))));
        store.set_catalogue_open(true);
    });

    let handle = window.as_weak();
    let facade = Arc::clone(&backend);
    store.on_extension_chosen(move |id| {
        let Some(window) = handle.upgrade() else {
            return;
        };
        let store = window.global::<ApplicationsStore>();
        let label = tr("MCP bridge");
        let Ok(code) = facade.enrolment_open(&label, id.as_str()) else {
            return;
        };
        let program = std::env::current_exe()
            .unwrap_or_else(|_| "openptl".into())
            .display()
            .to_string();
        store.set_enrolment_label(label.into());
        store.set_enrolment_command(
            format!("claude mcp add openptl -- \"{program}\" mcp --token {code}").into(),
        );
        // Held in the store only while the drawer is open. The vault
        // keeps the digest and never the code, so closing this really
        // is the last time anybody sees it.
        store.set_enrolment_code(code.into());
        store.set_catalogue_open(false);
        refresh(&window, &facade);
    });

    let handle = window.as_weak();
    store.on_enrolment_dismissed(move || {
        let Some(window) = handle.upgrade() else {
            return;
        };
        window
            .global::<ApplicationsStore>()
            .set_enrolment_code(SharedString::new());
    });

    store.on_enrolment_copied(|text| super::clipboard::copy(text.as_str()));
    store.on_extension_link_opened(|link| {
        super::terminal_view_flow::open_url(link.as_str());
    });

    refresh(window, &backend);
}

/// Rebuilds the list.
pub fn refresh(window: &AppWindow, backend: &Backend) {
    // Brings what the two older files already say into `apps.bin`, once.
    // Without it the built-in bridge arrives with no grant, and every
    // server the person had released stops reaching it -- with the
    // screen showing a bridge that may do nothing and saying nothing
    // about why. It is idempotent: an application already known is left
    // alone, so a release removed on purpose does not come back.
    let _ = backend.apps_adopt_existing();
    let store = window.global::<ApplicationsStore>();
    let rows = list(backend);
    let grid = connections_flow::grid_rows(rows.clone(), |cells| ApplicationGridRow { cells });
    store.set_rows(ModelRc::new(VecModel::from(rows)));
    store.set_grid(ModelRc::new(VecModel::from(grid)));
}

fn builtin_exists(backend: &Backend) -> bool {
    backend
        .apps()
        .map(|payload| {
            payload
                .apps
                .iter()
                .any(|app| normalise_kind(&app.kind) == KIND_MCP)
        })
        .unwrap_or(false)
}

/// The built-in first, then the rest by name.
fn list(backend: &Backend) -> Vec<ApplicationRow> {
    let Ok(payload) = backend.apps() else {
        return vec![builtin_placeholder()];
    };

    let mut known: Vec<ApplicationRow> = payload.apps.iter().map(to_row).collect();
    known.sort_by(|left, right| left.label.to_lowercase().cmp(&right.label.to_lowercase()));

    let mut rows: Vec<ApplicationRow> = Vec::with_capacity(known.len() + 1);
    let builtin = known.iter().position(|row| row.builtin);
    match builtin {
        Some(at) => rows.push(known.remove(at)),
        // It ships with OpenPtl, so it is listed before it has ever run.
        None => rows.push(builtin_placeholder()),
    }
    rows.extend(known);
    rows
}

fn builtin_placeholder() -> ApplicationRow {
    ApplicationRow {
        // It has an identity before it has ever run: the operating system
        // recognises it by its executable, so there is no key to wait for
        // and nothing to pair. What it does not have yet is a client that
        // calls it, which is what the Install tab is for.
        key: BUILTIN_MCP_KEY.into(),
        label: tr(BUILTIN_MCP_LABEL).into(),
        kind: KIND_MCP.into(),
        kind_label: tr(BUILTIN_MCP_LABEL).into(),
        summary: tr("Nothing allowed yet").into(),
        last_seen: SharedString::new(),
        window_left: SharedString::new(),
        lapsed: false,
        builtin: true,
        paired: true,
        enabled: true,
        can_toggle: true,
    }
}

fn to_row(app: &App) -> ApplicationRow {
    let kind = normalise_kind(&app.kind);
    ApplicationRow {
        key: app.key.as_str().into(),
        label: label_of(app).into(),
        kind: kind.into(),
        kind_label: kind_label(kind).into(),
        summary: summary_of(app).into(),
        last_seen: SharedString::new(),
        builtin: kind == KIND_MCP,
        paired: !app.key.is_empty(),
        enabled: app.enabled && app.active(),
        window_left: window_left(app).into(),
        lapsed: !app.key.is_empty() && app.enabled && !app.active(),
        // Nothing to switch before there is a key: the record it would be
        // written to does not exist yet.
        can_toggle: !app.key.is_empty(),
    }
}

fn label_of(app: &App) -> String {
    if !app.label.trim().is_empty() {
        return app.label.clone();
    }
    kind_label(normalise_kind(&app.kind))
}

fn kind_label(kind: &str) -> String {
    match kind {
        KIND_MCP => tr(BUILTIN_MCP_LABEL),
        KIND_BROWSER => tr("Browser extension"),
        other => other.to_string(),
    }
}

/// "3 permissions · 2 connections", assembled once here.
///
/// A card must not do this arithmetic: a grid draws many of them, and the
/// same sum written in a layout language is the same sum written twice.
fn summary_of(app: &App) -> String {
    let scopes = permissions::clean(&app.scopes).len();
    let released = app.servers.len();
    if scopes == 0 {
        return tr("Nothing allowed yet");
    }
    let permissions = tr_n("{n} permission", "{n} permissions", scopes as i64);
    if released == 0 {
        return permissions;
    }
    let connections = tr_n("{n} connection", "{n} connections", released as i64);
    format!("{permissions}  ·  {connections}")
}

/// Fills the editor for one application.
fn open_editor(window: &AppWindow, backend: &Backend, key: &str) {
    let store = window.global::<ApplicationsStore>();
    let found = backend.apps().ok().and_then(|payload| {
        payload
            .apps
            .iter()
            .find(|app| {
                if key.is_empty() || key == BUILTIN_MCP_KEY {
                    normalise_kind(&app.kind) == KIND_MCP
                } else {
                    app.key == key
                }
            })
            .cloned()
    });
    let app = found.unwrap_or(App {
        kind: KIND_MCP.into(),
        ..App::default()
    });

    store.set_editing(to_row(&app));
    store.set_draft_label(label_of(&app).into());
    store.set_scope_groups(ModelRc::new(VecModel::from(scope_groups(&app))));
    store.set_releases(ModelRc::new(VecModel::from(release_rows(backend, &app))));
    store.set_reaches_a_connection(permissions::touches_a_connection(&app.scopes));
    // Only the bridge gets install rows: the extension arrives by asking
    // to be registered, so there is no command for the person to run.
    let installs = if normalise_kind(&app.kind) == KIND_MCP {
        super::applications_install::rows()
    } else {
        Vec::new()
    };
    store.set_installs(ModelRc::new(VecModel::from(installs)));
    store.set_window_options(ModelRc::new(VecModel::from(window_options())));
    store.set_window_hours(window_hours(&app).into());
    store.set_window_label(window_label(&app).into());
    store.set_editor_open(true);
}

/// Every scope in the catalogue, in catalogue order, each carrying the
/// heading it belongs under.
fn scope_rows(app: &App) -> Vec<ScopeRow> {
    let grant = Grant {
        scopes: app.scopes.clone(),
    };
    let mut rows = Vec::with_capacity(permissions::CATALOGUE.len());
    for scope in permissions::CATALOGUE {
        let heading = scope.group.heading();
        let held = grant.holds(scope.id);
        rows.push(ScopeRow {
            id: scope.id.into(),
            label: tr(scope.label).into(),
            caution: if scope.caution.is_empty() {
                SharedString::new()
            } else {
                tr(scope.caution).into()
            },
            group: tr(heading).into(),
            held,
            // Reached through another scope and not ticked. Shown apart,
            // because a tick the person did not make is one they cannot
            // trust when they come back to check.
            covered: !held && grant.reaches(scope.id),
            per_connection: scope.per == Per::Connection,
        });
    }
    rows
}

/// Scope ids this grant holds that can be narrowed per connection.
fn narrowable_of(backend: &Backend, key: &str) -> Vec<String> {
    let Some(app) = backend
        .apps()
        .ok()
        .and_then(|payload| payload.apps.iter().find(|app| app.key == key).cloned())
    else {
        return Vec::new();
    };
    narrowable(&app)
}

fn narrowable(app: &App) -> Vec<String> {
    let grant = Grant {
        scopes: app.scopes.clone(),
    };
    permissions::CATALOGUE
        .iter()
        .filter(|scope| scope.per == Per::Connection && grant.reaches(scope.id))
        .map(|scope| scope.id.to_string())
        .collect()
}

fn release_rows(backend: &Backend, app: &App) -> Vec<ReleaseRow> {
    let Ok(profiles) = backend.connections() else {
        return Vec::new();
    };
    let narrowable = narrowable(app);

    profiles
        .iter()
        .map(|profile| {
            let released = app.server(&profile.id);
            let scopes: Vec<ReleaseScope> = narrowable
                .iter()
                .map(|id| ReleaseScope {
                    id: id.as_str().into(),
                    label: permissions::find(id)
                        .map(|scope| tr(scope.label))
                        .unwrap_or_default()
                        .into(),
                    // An empty row means everything the grant allows, which
                    // is what every row written before narrowing meant.
                    allowed: released
                        .map(|server| {
                            server.scopes.is_empty() || server.scopes.iter().any(|held| held == id)
                        })
                        .unwrap_or(false),
                })
                .collect();

            ReleaseRow {
                connection_id: profile.id.as_str().into(),
                name: profile.name.as_str().into(),
                address: format!("{}:{}", profile.host, profile.port).into(),
                released: released.is_some(),
                ask_every_command: released
                    .map(|server| server.ask_every_command)
                    .unwrap_or(true),
                scopes: ModelRc::new(VecModel::from(scopes)),
                moved: released
                    .map(|server| {
                        !server
                            .pinned
                            .still_matches(&profile.host, profile.port, &profile.username)
                    })
                    .unwrap_or(false),
            }
        })
        .collect()
}

fn pin_of(backend: &Backend, connection_id: &str) -> Pinned {
    backend
        .connections()
        .ok()
        .and_then(|profiles| {
            profiles
                .iter()
                .find(|profile| profile.id == connection_id)
                .map(|profile| Pinned {
                    address: profile.host.clone(),
                    port: profile.port,
                    username: profile.username.clone(),
                })
        })
        .unwrap_or_default()
}

/// Reads, changes and writes one application.
///
/// Writing goes through `app_save`, which is where migration, `clean` and
/// the row trimming live: nothing here may reach `apps.bin` around it.
fn edit(backend: &Backend, key: &str, change: impl FnOnce(&mut App)) {
    let found = backend.apps().ok().and_then(|payload| {
        payload
            .apps
            .iter()
            .find(|app| {
                if key.is_empty() || key == BUILTIN_MCP_KEY {
                    normalise_kind(&app.kind) == KIND_MCP
                } else {
                    app.key == key
                }
            })
            .cloned()
    });
    let mut app = found.unwrap_or(App {
        key: if key.is_empty() {
            BUILTIN_MCP_KEY.to_string()
        } else {
            key.to_string()
        },
        kind: KIND_MCP.into(),
        ..App::default()
    });
    change(&mut app);
    if app.key.trim().is_empty() {
        // Nothing to write against: the application has not proved a key
        // yet. What the person chose is kept on screen and saved the
        // moment it connects and is confirmed.
        return;
    }
    if let Ok(saved) = backend.app_save(app) {
        mirror_to_agent_access(backend, &saved);
    }
}

/// The catalogue, in catalogue order, cut into its headings.
///
/// Grouped here and not in the view: a `for` that has to look at the
/// previous item to decide whether to draw a heading is a fold pretending
/// to be a loop, and it reads worse every time someone adds a scope.
fn scope_groups(app: &App) -> Vec<ScopeGroupRow> {
    let mut groups: Vec<(SharedString, SharedString, Vec<ScopeRow>)> = Vec::new();
    for (catalogued, scope) in permissions::CATALOGUE.iter().zip(scope_rows(app)) {
        let id: SharedString = catalogued.group.id().into();
        let heading = scope.group.clone();
        match groups.last_mut() {
            Some((known, _, scopes)) if *known == id => scopes.push(scope),
            _ => groups.push((id, heading, vec![scope])),
        }
    }
    groups
        .into_iter()
        .map(|(id, label, scopes)| ScopeGroupRow {
            // Covered counts as held here: a switch that stayed off while
            // every line under it read as allowed would be the screen
            // contradicting itself.
            all_held: scopes.iter().all(|scope| scope.held || scope.covered),
            id,
            label,
            scopes: ModelRc::new(VecModel::from(scopes)),
        })
        .collect()
}

/// How long a grant may last, in hours. `0` is forever.
///
/// An hour is the default and forever is last and marked, because the
/// shape of the list is itself the recommendation: whoever opens it sees
/// the short windows first and has to go past all of them to reach the
/// one that never ends.
const WINDOWS: &[(&str, &str)] = &[
    ("1", "1 hour"),
    ("3", "3 hours"),
    ("6", "6 hours"),
    ("9", "9 hours"),
    ("12", "12 hours"),
    ("24", "24 hours"),
    ("0", "Permanent (not recommended)"),
];

fn window_options() -> Vec<SelectOption> {
    WINDOWS
        .iter()
        .map(|(hours, label)| SelectOption {
            id: (*hours).into(),
            label: tr(label).into(),
        })
        .collect()
}

/// The hours an app's window is set to, as the picker's current value.
fn window_hours(app: &App) -> String {
    if app.allowed_until == 0 {
        return "0".to_string();
    }
    let left = app.allowed_until - Utc::now().timestamp();
    // Rounded UP: a window set to an hour reads as an hour for the whole
    // hour, instead of dropping to the next option a second later.
    let hours = (left.max(0) as f64 / 3600.0).ceil() as i64;
    WINDOWS
        .iter()
        .map(|(hours, _)| *hours)
        .find(|option| option.parse::<i64>().unwrap_or(0) >= hours && *option != "0")
        .unwrap_or("24")
        .to_string()
}

fn window_label(app: &App) -> String {
    let current = window_hours(app);
    WINDOWS
        .iter()
        .find(|(hours, _)| *hours == current)
        .map(|(_, label)| tr(label))
        .unwrap_or_default()
}

/// "lapses in 47 min", or empty when it never does.
fn window_left(app: &App) -> String {
    if app.allowed_until == 0 || app.key.is_empty() {
        return String::new();
    }
    let left = app.allowed_until - Utc::now().timestamp();
    if left <= 0 {
        return tr("lapsed");
    }
    if left < 3600 {
        return tr_n("lapses in {n} min", "lapses in {n} min", left / 60);
    }
    tr_n("lapses in {n} h", "lapses in {n} h", left / 3600)
}

/// Mirrors the built-in bridge's grant into `agent_access.bin`.
///
/// **This is a projection, not a second decision.** `apps.bin` is where
/// the person's answer lives; the agent path still reads the older file,
/// so a release made on this screen would otherwise do nothing at all —
/// which is exactly what happened: the connection was released here, the
/// AI never saw it, and there was no message anywhere saying why.
///
/// It goes away the moment the agent path reads the grant directly,
/// which is part of moving it onto the route layer. Until then: every
/// write to the built-in app's connections has to come through here, and
/// nothing else may write `agent_access.bin`.
fn mirror_to_agent_access(backend: &Backend, app: &App) {
    if normalise_kind(&app.kind) != KIND_MCP {
        return;
    }
    let Ok(mut access) = backend.agent_access() else {
        return;
    };
    // The card's switch and the grant's window both have to reach the
    // agent, or turning it off would leave it running.
    access.enabled = app.enabled && app.active() && app.allows(permissions::SSH_EXEC);
    access.servers = app
        .servers
        .iter()
        .filter(|server| app.may(&server.connection_id, permissions::SSH_EXEC))
        .map(|server| AgentServer {
            connection_id: server.connection_id.clone(),
            mode: if server.ask_every_command {
                AgentMode::Ask
            } else {
                AgentMode::Free
            },
        })
        .collect();
    let _ = backend.agent_access_save(&access);
}

/// The catalogue: what OpenPtl provides, then what the list adds.
///
/// The built-in entries are written here because OpenPtl is what
/// provides them. Everything else is a link, and deliberately only a
/// link: a copy of somebody else's install steps goes stale without
/// anybody noticing, and the person ends up following instructions for
/// a version that no longer exists.
fn catalogue(published: &[ExtensionEntry]) -> Vec<ExtensionRow> {
    let mut rows = vec![ExtensionRow {
        id: "mcp".into(),
        label: tr("MCP bridge").into(),
        summary: tr("Lets an AI client use the servers you release. Ships with OpenPtl.").into(),
        kind: KIND_MCP.into(),
        builtin: true,
        link: SharedString::new(),
    }];
    rows.extend(published.iter().map(|entry| ExtensionRow {
        id: entry.id.as_str().into(),
        label: entry.label.as_str().into(),
        summary: entry.summary.as_str().into(),
        kind: entry.kind.as_str().into(),
        builtin: false,
        // The instructions page, falling back to the home page: a row
        // that opens nothing is worse than one that opens the front
        // door of whoever makes it.
        link: if entry.instructions.is_empty() {
            entry.homepage.as_str().into()
        } else {
            entry.instructions.as_str().into()
        },
    }));
    rows
}
