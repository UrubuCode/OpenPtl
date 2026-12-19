//! The single entry point for application requests.
//!
//! Every transport ends here: the browser's encrypted channel, the MCP
//! bridge, and anything added later. One door, so that authorization cannot
//! be forgotten in a second one — which is exactly what happened with the
//! two systems this replaces, each having grown its own answer to "may this
//! client do that".
//!
//! The transports do not call it yet. The browser path and the AI path
//! still answer through their own request enums, and switching them over is
//! the next step; until then this is where a client should be pointed, and
//! what the published contract describes.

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
}
