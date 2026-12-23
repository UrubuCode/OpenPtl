//! `/v1/vaults` — which vaults exist, and locking.
//!
//! The listing is NOT public, even though it decrypts nothing. A vault
//! label is usually a client's name, an employer's, a side project's: the
//! list of them is a map of the person's life, and handing it to any
//! program that asks would be giving away for free what the rest of this
//! file is built to protect.
//!
//! There is no unlock route. The master password does not cross an
//! application: making every third-party client a place where it gets
//! typed is how one of them eventually keeps it. Unlocking happens in the
//! OpenPtl window, by the person.

use serde_json::json;

use super::{authorize, Call, Method, Reply};
use crate::backend::Backend;
use crate::permissions;

pub(super) fn handle(backend: &Backend, call: &Call) -> Reply {
    match (call.method, call.path.len()) {
        (Method::Get, 1) => list(backend, call),
        // Locking takes nothing away and needs no scope: a client that
        // decides to close the vault is being careful, not nosy.
        (Method::Post, 2) if call.path[1] == "lock" => lock(backend),
        _ => Reply::not_found(),
    }
}

fn list(backend: &Backend, call: &Call) -> Reply {
    if let Some(refusal) = authorize(backend, call, permissions::WEBSITES_LIST) {
        return refusal;
    }
    let Ok(vaults) = backend.vaults() else {
        return Reply::bad_request("could not read the list of vaults");
    };
    let items: Vec<_> = vaults
        .iter()
        .map(|vault| json!({ "id": vault.id, "label": vault.label }))
        .collect();
    Reply::ok(json!({ "vaults": items }))
}

fn lock(backend: &Backend) -> Reply {
    match backend.lock() {
        Ok(_) => Reply::ok(json!({ "locked": true })),
        Err(error) => Reply::bad_request(&format!("{error}")),
    }
}
