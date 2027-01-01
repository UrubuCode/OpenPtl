//! The tools that organize the vault's connections.

use serde_json::{json, Value};

/// Tools that become a change of the same name in the application.
const CHANGES: [&str; 7] = [
    "save_connection",
    "move_connections",
    "delete_connections",
    "create_group",
    "edit_group",
    "delete_group",
    "clear_connections",
];

pub(super) fn tools() -> Vec<Value> {
    let path = |description: &str| {
        json!({
            "type": "array", "items": { "type": "string" },
            "description": format!("{description} Path from the root inwards, like [\"Clients\", \"Marketing\"]; [] is the root."),
        })
    };
    let ids = json!({
        "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 500,
        "description": "Ids from list_connections.",
    });
    let text = |description: &str| json!({ "type": "string", "description": description });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        // The tools were renamed to English and this test was not, so every
        // destructive tool was advertised as harmless.
        let destructive = name.starts_with("delete") || name.starts_with("clear");
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
            "annotations": {
                "readOnlyHint": name == "list_connections",
                "destructiveHint": destructive,
            },
        })
    };
    vec![
        tool(
            "list_connections",
            "Lists all the vault's connections and groups, released for connecting or not. It does not \
             include passwords, only whether a credential exists. Needs the connections.read permission, which OpenPtl asks for in its window if missing.",
            json!({}),
            &[],
        ),
        tool(
            "save_connection",
            "Creates a connection, or edits the one with the given id; whatever is not sent stays as it is. It does not \
             accept a password or a key: the user enters them in the window, which also asks when you connect to a connection that has none. Needs the connections.write permission.",
            json!({
                "id": text("Only when editing."),
                "name": text("How it appears in the list."),
                "address": text("Host or IP. Required when creating."),
                "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                "username": text("SSH user."),
                "group": path("Where to store it; created if it does not exist."),
            }),
            &[],
        ),
        tool(
            "move_connections",
            "Puts connections in a group, creating the group if needed. Needs the connections.write permission.",
            json!({ "connections": ids, "group": path("The destination.") }),
            &["connections", "group"],
        ),
        tool(
            "delete_connections",
            "Deletes connections, along with the password stored in them. This cannot be undone. Needs the \
             connections.write permission.",
            json!({ "connections": ids }),
            &["connections"],
        ),
        tool(
            "create_group",
            "Creates a group and any that are missing above it. Needs the connections.write permission.",
            json!({ "group": path("The new group.") }),
            &["group"],
        ),
        tool(
            "edit_group",
            "Renames a group or moves it inside another, with everything in it. Needs the connections.write \
             permission.",
            json!({
                "group": path("The current group."),
                "name": text("The new name."),
                "inside": path("The group that will now contain it."),
            }),
            &["group"],
        ),
        tool(
            "delete_group",
            "Deletes only the group: what is in it moves up one level. Needs the connections.write permission.",
            json!({ "group": path("The group.") }),
            &["group"],
        ),
        tool(
            "clear_connections",
            "Deletes ALL connections and groups. This cannot be undone: use it only if the user asked. Needs the \
             connections.write permission.",
            json!({}),
            &[],
        ),
        tool(
            "import_termius",
            "Brings in from this computer's Termius the servers, keys and groups that are missing. It does not \
             repeat or replace. Termius must be closed. Needs the connections.import permission.",
            json!({}),
            &[],
        ),
    ]
}

pub(super) fn to_app(tool: &str, arguments: &Value) -> Option<Value> {
    match tool {
        "list_connections" => Some(json!({ "kind": "organization" })),
        "import_termius" => Some(json!({ "kind": "import_termius" })),
        change if CHANGES.contains(&change) => {
            let mut fields = arguments.as_object().cloned().unwrap_or_default();
            fields.insert("action".into(), json!(change));
            Some(json!({ "kind": "change", "change": fields }))
        }
        _ => None,
    }
}

pub(super) fn to_text(tool: &str, data: &Value) -> String {
    match tool {
        // As JSON: name and group are free text and must not be confused with
        // the rest of the line.
        "list_connections" => data.to_string(),
        "save_connection" => format!("Done. Id: {}", data["id"].as_str().unwrap_or_default()),
        "import_termius" => format!("Imported: {data}"),
        _ => "Done.".into(),
    }
}
