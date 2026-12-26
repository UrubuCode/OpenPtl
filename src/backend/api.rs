//! The single entry point for application requests.
//!
//! Every transport ends here: the browser's encrypted channel, the MCP
//! bridge, and anything added later. One door, so that authorization cannot
//! be forgotten in a second one — which is exactly what happened with the
//! two systems this replaces, each having grown its own answer to "may this
//! client do that".
//!
//! # How a transport reaches it
//!
//! A transport holds the vault, not the `Backend`: the links are built
//! inside `Backend::new`, so the `Arc` the interface layer creates does not
//! exist yet when they are born. `ApiHost` is the way back — a `Weak` the
//! interface installs right after `Arc::new`, resolved once per request.
//!
//! `Weak` and not `Arc` because the `Backend` owns the links: handing one
//! an owning reference back would make a cycle neither side ever drops, and
//! the vault would stay in memory for the life of the process after the
//! window closed.

use std::sync::{Arc, OnceLock, Weak};

use serde_json::json;

use super::Backend;
use crate::http::{self, Call, Reply};

impl Backend {
    /// Serves one application call.
    ///
    /// Takes the caller's public key inside the call: identity is the key
    /// and nothing else, so a transport that cannot prove which key it is
    /// carrying has nothing to put here.
    pub fn api(&self, call: &Call) -> Reply {
        http::dispatch(self, call)
    }

    /// Lets the transports reach `api`. Called once, after `Arc::new`.
    ///
    /// Idempotent: installing twice keeps the first, because a second
    /// `Backend` serving the same channel would be a second vault.
    pub fn wire_api(self: &Arc<Self>) {
        self.browser.api().install(self);
        self.agent.api().install(self);
    }
}

/// A transport's way back to the `Backend` that owns it.
#[derive(Default)]
pub(super) struct ApiHost(OnceLock<Weak<Backend>>);

impl ApiHost {
    pub(super) fn install(&self, backend: &Arc<Backend>) {
        // `set` fails only when already installed, which is the idempotence
        // promised above and not an error worth propagating.
        let _ = self.0.set(Arc::downgrade(backend));
    }

    /// Answers a call, or says the application is not up.
    ///
    /// Two different silences end here and they are NOT the same thing:
    /// never wired is a wiring bug in our own startup, and a dead `Weak` is
    /// the window closing while a request was in flight. Both are answered
    /// the same to the client, because neither is its fault and there is
    /// nothing it can do differently — but only the first is a bug, so it
    /// is worth being able to tell them apart in a log later.
    pub(super) fn serve(&self, call: &Call) -> Reply {
        match self.0.get().and_then(Weak::upgrade) {
            Some(backend) => backend.api(call),
            None => Reply {
                status: 503,
                body: json!({ "error": "not_ready" }),
            },
        }
    }
}
