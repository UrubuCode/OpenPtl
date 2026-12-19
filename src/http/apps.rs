//! `/v1/apps` — what an application may see about itself.
//!
//! Itself, and nothing else. A client reading the list of OTHER authorized
//! applications would learn which browser the person uses and which AI
//! client is installed, which is reconnaissance and not a feature. The full
//! list exists in the OpenPtl window, for the person.

use serde_json::json;

use super::{Call, Method, Reply};
use crate::backend::Backend;

pub(super) fn handle(backend: &Backend, call: &Call) -> Reply {
    match (call.method, call.path.len()) {
        (Method::Get, 2) if call.path[1] == "me" => me(backend, call),
        _ => Reply::not_found(),
    }
}

/// Needs no scope: an application is always allowed to ask what it may do.
/// Refusing would only make it guess by trying every route.
fn me(backend: &Backend, call: &Call) -> Reply {
    if call.app_key.is_empty() {
        return Reply::unknown_app();
    }
    let Ok(apps) = backend.apps() else {
        return Reply::locked();
    };
    let Some(app) = apps.find(&call.app_key) else {
        return Reply::unknown_app();
    };
    Reply::ok(json!({
        "rotulo": app.label,
        "tipo": app.kind,
        "escopos": app.scopes,
        "servidores": app.servers.iter().map(|server| json!({
            "conexao": server.connection_id,
            "perguntar_cada_comando": server.ask_every_command,
        })).collect::<Vec<_>>(),
    }))
}
