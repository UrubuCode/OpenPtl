//! Tests for the protocol translation.
//!
//! Split out of `protocol.rs` only because that file reached the
//! project's 500-line limit; the module path is unchanged.

use super::*;

/// Every tool that returns something has to render it.
///
/// `stat_file` had no arm, so it fell through to "Done." and threw
/// away the four things it promises. The verbs left out here report
/// nothing by design -- they did a thing or they refused -- and for
/// those "Done." is the honest answer.
#[test]
fn a_tool_that_answers_with_data_never_renders_as_done() {
    let answers = [
        (
            "stat_file",
            json!({ "path": "/a", "kind": "file", "size": 10550 }),
        ),
        (
            "list_files",
            json!({ "entries": [{ "kind": "file", "name": "a", "size": 1 }] }),
        ),
        ("read_file", json!({ "offset": 0, "data": "QQ==" })),
        (
            "write_file",
            json!({ "written": 7, "done": true, "path": "/a" }),
        ),
        ("connect", json!({ "connection": "c1" })),
        ("execute", json!({ "result": "ok" })),
    ];
    for (tool, data) in answers {
        let text = to_text(tool, &data);
        assert_ne!(text, "Done.", "{tool} threw its answer away");
        assert!(!text.is_empty(), "{tool} rendered nothing");
    }
}

/// A release and a scope are two blockers, and the answer names both.
///
/// Reporting only the release is what sent the person to release the
/// connections, watch the list fill, and have `connect` refuse anyway
/// for the other reason -- which reads as the release not working. The
/// warning has to survive a FULL list, because that is the case where
/// everything already looks right.
#[test]
fn list_servers_warns_when_no_scope_reaches_a_connection() {
    let released = json!({
        "servers": [{ "id": "s1", "name": "Loja", "protocols": ["ssh"] }],
        "connections_in_vault": 1,
        "grant_touches_connections": false,
    });
    let text = to_text("list_servers", &released);
    assert!(text.contains("Loja"), "{text}");
    assert!(text.contains(crate::permissions::SSH_EXEC), "{text}");

    let none = json!({
        "servers": [],
        "connections_in_vault": 4,
        "grant_touches_connections": false,
    });
    let text = to_text("list_servers", &none);
    assert!(text.contains("released to this application"), "{text}");
    assert!(text.contains(crate::permissions::SSH_EXEC), "{text}");

    // Holding the scope says nothing extra: a warning that is always on
    // screen is a warning nobody reads.
    let fine = json!({
        "servers": [{ "id": "s1", "name": "Loja", "protocols": ["ssh"] }],
        "connections_in_vault": 1,
        "grant_touches_connections": true,
    });
    let text = to_text("list_servers", &fine);
    assert!(!text.contains("request_access"), "{text}");
}

/// The details, not just "not Done.".
/// The copy tool is declared, asks for the four fields, and its
/// answer carries the evidence.
///
/// The size and the hash are the point: without them the caller has
/// to read the file back to know what landed, which is the cost the
/// whole verb exists to avoid.
#[test]
fn copy_file_is_offered_and_reports_size_and_hash() {
    let offered = tools();
    let found = offered["tools"]
        .as_array()
        .expect("a list of tools")
        .iter()
        .find(|tool| tool["name"] == "copy_file")
        .expect("copy_file is not offered");
    let required = found["inputSchema"]["required"]
        .as_array()
        .expect("required")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    assert_eq!(required, ["from", "from_path", "to", "to_path"]);

    let request = to_app(
        "copy_file",
        &json!({ "from": "a", "from_path": "/x", "to": "b", "to_path": "/y" }),
    )
    .expect("copy_file has no request shape");
    assert_eq!(request["kind"], "copy");
    assert_eq!(request["from_path"], "/x");
    assert_eq!(request["to"], "b");

    let text = to_text(
        "copy_file",
        &json!({ "from": "/x", "to": "/y", "bytes": 10550, "sha256": "abc123" }),
    );
    assert!(text.contains("10550"), "no size: {text}");
    assert!(text.contains("abc123"), "no hash: {text}");
}

#[test]
fn stat_file_reports_the_size_the_kind_and_the_mode() {
    let data = json!({
        "path": "/var/www/theme.php",
        "kind": "file",
        "size": 10550,
        "mode": 0o644,
        "modified": 1_766_000_000,
    });
    let text = to_text("stat_file", &data);
    assert!(text.contains("10550"), "no size: {text}");
    assert!(text.contains("file"), "no kind: {text}");
    assert!(text.contains("644"), "no mode: {text}");
    assert!(text.contains("/var/www/theme.php"), "no path: {text}");
}
