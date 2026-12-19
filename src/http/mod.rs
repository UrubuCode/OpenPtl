//! The route layer: what an application may ask for, and who may ask.
//!
//! # Why there is no listening socket here
//!
//! The routes are shaped like HTTP — a method, a path, a body, a status —
//! because that is a contract other people can read and write clients
//! against. What they do NOT do is bind a TCP port, and that is deliberate:
//!
//! Loopback is not private. Any page open in any browser can reach
//! `127.0.0.1`, through an ordinary form post or DNS rebinding; any other
//! account on the machine can connect; and whoever binds the port first
//! impersonates us and collects whatever the client sends. Today's channel
//! is a named pipe created with `first_pipe_instance`, or a socket with mode
//! 0600 — owned by the user and invisible to web pages. Trading that for TCP
//! would widen the attack surface in exchange for saving the extension a
//! native-messaging registration.
//!
//! So `dispatch` is the whole API, and the existing transports carry it: the
//! encrypted channel for the browser, stdio for MCP. If a real HTTP front is
//! ever wanted, it belongs in a separate process that speaks to this one —
//! never in the process that holds the master key — and it needs, at
//! minimum: bind to loopback only, a random port published in a 0600 file,
//! `Host` validated, every request carrying `Origin` refused, no CORS
//! headers, no Swagger UI served, and the master password never crossing it.
//!
//! # The shape
//!
//! `/v1/<area>/...`, one module per area. Every route states the scope it
//! needs, and routes that touch something expensive to get wrong state that
//! they always ask the person, whatever the scope says.

mod apps;
mod connections;
mod vaults;
mod websites;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::Backend;

/// A request that arrived through one of the transports.
#[derive(Debug, Clone, Deserialize)]
pub struct Call {
    pub method: Method,
    /// Already without the `/v1` prefix, split on `/`, empty parts dropped.
    pub path: Vec<String>,
    #[serde(default)]
    pub body: Value,
    /// Public key of the caller, in hex. Identity, and the only one.
    #[serde(default)]
    pub app_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Post,
    Delete,
}

/// What a route answers.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

impl Reply {
    pub fn ok(body: Value) -> Self {
        Self { status: 200, body }
    }

    /// The caller is not a known application.
    pub fn unknown_app() -> Self {
        Self {
            status: 401,
            // No detail on purpose: "this key is not registered" and "this
            // key was forgotten" are the same answer to someone probing.
            body: json!({ "erro": "aplicativo não autorizado" }),
        }
    }

    /// Known, but without the scope.
    ///
    /// Names the missing scope, because the application has to be able to
    /// ask the person for it, and hiding it would only make the client
    /// guess.
    pub fn missing_scope(scope: &str) -> Self {
        Self {
            status: 403,
            body: json!({ "erro": "falta permissão", "escopo": scope }),
        }
    }

    /// The vault is locked. Nothing is served, and no route unlocks it.
    pub fn locked() -> Self {
        Self {
            status: 423,
            body: json!({ "erro": "cofre trancado" }),
        }
    }

    pub fn not_found() -> Self {
        Self {
            status: 404,
            body: json!({ "erro": "rota desconhecida" }),
        }
    }

    pub fn bad_request(reason: &str) -> Self {
        Self {
            status: 400,
            body: json!({ "erro": reason }),
        }
    }

    /// The person has to answer in the window first.
    pub fn needs_the_person() -> Self {
        Self {
            status: 428,
            body: json!({ "erro": "esperando a sua confirmação na janela" }),
        }
    }
}

/// Routes a call. The one entry point.
///
/// Authorization happens here and not inside each route, so that adding a
/// route cannot accidentally add an unguarded one: a path that names no
/// scope does not reach the vault.
pub fn dispatch(backend: &Backend, call: &Call) -> Reply {
    let area = call.path.first().map(String::as_str).unwrap_or_default();
    match resolve(area) {
        Some(Area::Vaults) => vaults::handle(backend, call),
        Some(Area::Apps) => apps::handle(backend, call),
        Some(Area::Websites) => websites::handle(backend, call),
        Some(Area::Connections) => connections::handle(backend, call),
        Some(Area::SelfService) => Reply {
            status: 403,
            body: json!({ "erro": "autorizar aplicativo só na janela do OpenPtl" }),
        },
        None => Reply::not_found(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Area {
    Vaults,
    Apps,
    Websites,
    Connections,
    /// Granting permissions to oneself. Named so it can be REFUSED, not so
    /// it can be served: a program able to widen its own scopes would make
    /// every other check in this file decoration.
    SelfService,
}

fn resolve(area: &str) -> Option<Area> {
    match area {
        "vaults" => Some(Area::Vaults),
        "apps" => Some(Area::Apps),
        "websites" => Some(Area::Websites),
        "connections" => Some(Area::Connections),
        "app-register" | "app-update" => Some(Area::SelfService),
        _ => None,
    }
}

/// Checks the caller holds a scope, with the vault open.
///
/// Order matters: a locked vault answers "locked" before anything else, so
/// that a probe cannot learn which scopes a key holds while the vault is
/// closed.
pub(crate) fn authorize(backend: &Backend, call: &Call, scope: &str) -> Option<Reply> {
    let open = backend
        .status()
        .map(|status| !status.locked)
        .unwrap_or(false);
    if !open {
        return Some(Reply::locked());
    }
    if call.app_key.is_empty() {
        return Some(Reply::unknown_app());
    }
    match backend.apps().ok()?.find(&call.app_key) {
        Some(app) if app.allows(scope) => None,
        Some(_) => Some(Reply::missing_scope(scope)),
        None => Some(Reply::unknown_app()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registering must never be reachable from the API.
    #[test]
    fn registering_is_known_only_to_be_refused() {
        assert_eq!(resolve("app-register"), Some(Area::SelfService));
        assert_eq!(resolve("app-update"), Some(Area::SelfService));
    }

    #[test]
    fn an_unknown_area_is_not_found() {
        assert_eq!(resolve("telemetria"), None);
        assert_eq!(resolve(""), None);
    }

    /// Every refusal has to say something, and never the same thing for
    /// "unknown key" and "known key without the scope" — except to someone
    /// probing, who gets the same 401 either way.
    #[test]
    fn the_refusals_are_distinct_and_say_why() {
        assert_eq!(Reply::unknown_app().status, 401);
        assert_eq!(Reply::locked().status, 423);
        assert_eq!(Reply::needs_the_person().status, 428);
        let missing = Reply::missing_scope(crate::permissions::SITES_FILL);
        assert_eq!(missing.status, 403);
        assert!(missing.body.to_string().contains("sites.fill"));
    }
}
