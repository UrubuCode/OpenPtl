//! `/v1/websites` — the site logins.
//!
//! Listing and filling are separate scopes because they are separate
//! risks: a client that only fills forms never needs the whole inventory,
//! and one that only lists never needs a password.

use serde_json::json;

use super::{authorize, Call, Method, Reply};
use crate::backend::Backend;
use crate::permissions;

pub(super) fn handle(backend: &Backend, call: &Call) -> Reply {
    match (call.method, call.path.len()) {
        (Method::Get, 1) => list(backend, call),
        (Method::Get, 3) if call.path[2] == "secret" => secret(backend, call),
        _ => Reply::not_found(),
    }
}

/// Summary only: name, user and addresses. Never a password, and never a
/// TOTP seed — the seed is a permanent secret, and handing it over once is
/// handing over every future code.
fn list(backend: &Backend, call: &Call) -> Reply {
    if let Some(refusal) = authorize(backend, call, permissions::WEBSITES_LIST) {
        return refusal;
    }
    let Ok(logins) = backend.site_logins() else {
        return Reply::bad_request("could not read the logins");
    };
    let items: Vec<_> = logins
        .iter()
        .map(|login| {
            json!({
                "id": login.id,
                "title": login.title,
                "username": login.username,
                "sites": login.uris.iter().map(|uri| &uri.uri).collect::<Vec<_>>(),
                "has_code": login.has_totp,
            })
        })
        .collect();
    Reply::ok(json!({ "logins": items }))
}

/// The password of one login.
///
/// This route is where the honest label on `sites.fill` comes from: the
/// scope reaches any login in the vault. The rate limit that keeps a
/// compromised client from sweeping the whole list lives in the browser
/// path (`backend/browser/burst.rs`) and has to be shared with this one
/// before any third party speaks here. Until then this stays behind the
/// same confirmation the window already asks for.
fn secret(backend: &Backend, call: &Call) -> Reply {
    if let Some(refusal) = authorize(backend, call, permissions::WEBSITES_FILL) {
        return refusal;
    }
    let id = &call.path[1];
    match backend.site_login(id) {
        Ok(login) => Reply::ok(json!({
            "username": login.username,
            "password": login.password.expose(),
        })),
        Err(_) => Reply::not_found(),
    }
}
