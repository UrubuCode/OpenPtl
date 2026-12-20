//! `/v1/connections` — the servers.
//!
//! Opening one ALWAYS asks the person, whatever the application holds. It
//! is the moment a stored credential is used in their name, and the moment
//! the visible block is born; a token cannot stand in for that.
//!
//! Addressing is by connection id, never by address. The id says nothing on
//! its own, and an application that could name a server by IP could discover
//! which addresses exist by asking for them one at a time.

use serde_json::json;

use super::{authorize, Call, Method, Reply};
use crate::backend::Backend;
use crate::permissions;

pub(super) fn handle(backend: &Backend, call: &Call) -> Reply {
    match (call.method, call.path.len()) {
        (Method::Get, 1) => list(backend, call),
        (Method::Post, 3) if call.path[2] == "connect" => connect(backend, call),
        _ => Reply::not_found(),
    }
}

/// Only the servers released to THIS application.
///
/// Holding `servers.use` is not enough: the server has to be on the
/// application's list. And a server that is not released is reported the
/// same as one that does not exist — telling them apart would let an
/// application map the vault by elimination.
fn list(backend: &Backend, call: &Call) -> Reply {
    if let Some(refusal) = authorize(backend, call, permissions::SERVERS_USE) {
        return refusal;
    }
    let Ok(apps) = backend.apps() else {
        return Reply::locked();
    };
    let Some(app) = apps.find(&call.app_key) else {
        return Reply::unknown_app();
    };
    let Ok(profiles) = backend.connections() else {
        return Reply::bad_request("could not read the connections");
    };

    let items: Vec<_> = profiles
        .iter()
        .filter(|profile| app.server(&profile.id).is_some())
        .map(|profile| json!({ "id": profile.id, "name": profile.name }))
        .collect();
    Reply::ok(json!({ "connections": items }))
}

/// Opening always goes through the window.
///
/// The route exists to say so, and to be the place where the request is
/// queued once the single approval queue is in. Answering "not yet" is the
/// correct answer, not a placeholder: a client has to handle it anyway,
/// because the person may take a minute or say no.
fn connect(backend: &Backend, call: &Call) -> Reply {
    if let Some(refusal) = authorize(backend, call, permissions::SERVERS_USE) {
        return refusal;
    }
    let id = &call.path[1];
    if backend.app_server(&call.app_key, id).is_none() {
        // Not released and does not exist answer the same.
        return Reply::not_found();
    }
    Reply::needs_the_person()
}
