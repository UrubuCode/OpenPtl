//! Route calls arriving from the extension.
//!
//! The extension used to have a verb per feature on this channel, decided
//! here; now it sends the route and this file only carries it to
//! `src/http`. The difference matters for one reason: a verb decided here
//! answered whatever this file chose to answer, and two of those verbs —
//! unlocking and changing the master password — are reaches the route
//! layer does not grant to anybody. Carrying instead of deciding is what
//! makes "there is no unlock route" true for the browser as well.
//!
//! # The key is the channel's, never the body's
//!
//! `app_key` is filled in from the peer the channel derived, so a client
//! cannot name another application in a request. That is the whole
//! identity check, and the reason this file never reads a key out of the
//! payload.

use serde::Deserialize;
use serde_json::{json, Value};

use super::items::Answer;
use super::BrowserLink;
use crate::http::{Call, Method};
use crate::libs::app_identity;
use crate::libs::browser_channel::PublicBytes;

/// What the extension sends for a route call.
#[derive(Debug, Deserialize)]
pub(super) struct RouteCall {
    method: String,
    /// With or without the `/v1` prefix; both are accepted because a client
    /// writing the documented path should not be punished for it.
    path: String,
    #[serde(default)]
    body: Value,
}

impl BrowserLink {
    /// Serves one route call for the application that owns `key`.
    ///
    /// Every refusal comes from the route layer, including "the vault is
    /// locked" and "this key is not an application": answering those here
    /// would be a second authorization, and a second one is what the
    /// single door exists to prevent.
    pub(super) fn serve_call(&self, key: &PublicBytes, call: RouteCall) -> Answer {
        let Some(method) = method_of(&call.method) else {
            return (
                "call",
                json!({ "status": 405, "body": { "error": "unknown_method" } }),
            );
        };
        let reply = self.api().serve(&Call {
            method,
            path: segments_of(&call.path),
            body: call.body,
            app_key: app_identity::hex(key),
        });
        (
            "call",
            json!({ "status": reply.status, "body": reply.body }),
        )
    }
}

fn method_of(name: &str) -> Option<Method> {
    match name.to_ascii_uppercase().as_str() {
        "GET" => Some(Method::Get),
        "POST" => Some(Method::Post),
        "DELETE" => Some(Method::Delete),
        _ => None,
    }
}

/// Splits a path the way `Call` wants it: no `/v1`, no empty parts.
///
/// Empty parts are dropped rather than refused because `//websites` and
/// `/websites/` are the same route to any reader, and a client that built
/// its path by joining strings should not get a 404 for a trailing slash.
fn segments_of(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|part| !part.is_empty() && *part != "v1")
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_prefix_and_empty_parts_are_dropped() {
        assert_eq!(segments_of("/v1/websites"), vec!["websites"]);
        assert_eq!(segments_of("websites/"), vec!["websites"]);
        assert_eq!(
            segments_of("/v1/websites/abc/secret"),
            vec!["websites", "abc", "secret"]
        );
    }

    /// A route whose own name is `v1` would be unreachable. None exists,
    /// and this test is here so that adding one is a decision and not a
    /// surprise.
    #[test]
    fn nothing_is_called_v1() {
        assert!(segments_of("/v1/v1").is_empty());
    }

    #[test]
    fn only_the_three_methods_are_accepted() {
        assert_eq!(method_of("get"), Some(Method::Get));
        assert_eq!(method_of("POST"), Some(Method::Post));
        assert_eq!(method_of("DELETE"), Some(Method::Delete));
        assert_eq!(method_of("PUT"), None);
        assert_eq!(method_of(""), None);
    }
}
