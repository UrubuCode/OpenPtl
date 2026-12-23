//! How to register the MCP bridge with an AI client.
//!
//! One row per client, each with the exact text to run or paste. The
//! commands are built from this executable's own path, because the person
//! may have the application anywhere and a documented path would be wrong
//! for most of them.
//!
//! The registration formats were checked against each client's own
//! documentation in December 2026. They move: a wrong command here reads
//! as the bridge being broken, so if a client changes its shape, this is
//! the file to fix.

use super::InstallRow;
use crate::lang::tr;

/// Where this build of OpenPtl actually is.
///
/// Quoted in the shell forms because the usual install path on Windows has
/// a space in it, and an unquoted path there silently registers a command
/// that does not exist.
fn program() -> String {
    std::env::current_exe()
        .unwrap_or_else(|_| "openptl".into())
        .display()
        .to_string()
}

/// A JSON entry both Cursor and Gemini CLI take, and the shape most other
/// clients copy. Backslashes are escaped: a Windows path pasted raw into
/// JSON is an invalid escape, and the client reports a parse error rather
/// than a bad path.
fn json_entry(program: &str) -> String {
    let escaped = program.replace('\\', "\\\\");
    format!(
        "{{\n  \"mcpServers\": {{\n    \"openptl\": {{\n      \"command\": \"{escaped}\",\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}"
    )
}

pub fn rows() -> Vec<InstallRow> {
    let program = program();
    let json = json_entry(&program);
    vec![
        InstallRow {
            client: "Claude Code".into(),
            hint: tr("Run it in the terminal, once.").into(),
            command: format!("claude mcp add openptl -- \"{program}\" mcp").into(),
        },
        InstallRow {
            client: "Codex".into(),
            hint: tr("Run it in the terminal. It writes the entry into ~/.codex/config.toml.")
                .into(),
            command: format!("codex mcp add openptl -- \"{program}\" mcp").into(),
        },
        InstallRow {
            client: "Cursor".into(),
            hint: tr("Paste it into ~/.cursor/mcp.json, or .cursor/mcp.json inside a project.")
                .into(),
            command: json.clone().into(),
        },
        InstallRow {
            client: "Gemini CLI".into(),
            hint: tr("Paste it into ~/.gemini/settings.json.").into(),
            command: json.clone().into(),
        },
        InstallRow {
            client: tr("Any other client").into(),
            hint: tr("The plain MCP entry over stdio. Most clients take this shape.").into(),
            command: json.into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Windows path has backslashes, and JSON reads `\U` as an escape.
    /// Pasted raw, the client answers with a parse error and the person
    /// has no way to tell that from the bridge being broken.
    #[test]
    fn the_json_entry_escapes_a_windows_path() {
        let entry = json_entry(r"C:\Users\someone\openptl.exe");
        assert!(
            entry.contains(r"C:\\Users\\someone\\openptl.exe"),
            "{entry}"
        );
        assert!(
            serde_json::from_str::<serde_json::Value>(&entry).is_ok(),
            "it has to parse: {entry}",
        );
    }

    /// The usual install path has a space in it. Unquoted, the shell takes
    /// the first word as the program and registers something that is not
    /// there.
    #[test]
    fn the_shell_forms_quote_the_path() {
        let rows = rows();
        for row in rows.iter().take(2) {
            assert!(
                row.command.contains('"'),
                "{} does not quote the path: {}",
                row.client,
                row.command,
            );
        }
    }

    #[test]
    fn every_row_says_what_to_do_with_it() {
        for row in rows() {
            assert!(!row.client.is_empty());
            assert!(!row.hint.is_empty(), "{} has no hint", row.client);
            assert!(row.command.contains("openptl"), "{}", row.command);
        }
    }
}
