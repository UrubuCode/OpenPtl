//! What a finished command says back.

use serde_json::{json, Value};

use crate::libs::ssh::exec::{Captured, Ended, ExecOutput};

pub(super) fn summary(output: &ExecOutput) -> String {
    match (output.ended, output.exit_code) {
        (Ended::TimedOut, _) => "time limit reached; it may keep running on the server".into(),
        (Ended::Lost, _) => "connection lost; it may keep running on the server".into(),
        (Ended::Cancelled, _) => "interrupted; it may keep running on the server".into(),
        (Ended::Finished, Some(code)) => format!("finished with code {code}"),
        (Ended::Finished, None) => "finished without an exit code".into(),
    }
}

pub(super) fn report(output: &ExecOutput) -> Value {
    let stream =
        |captured: &Captured| json!({ "text": captured.text(), "skipped": captured.omitted() });
    json!({
        "result": summary(output),
        "exit_code": output.exit_code,
        "output": stream(&output.stdout),
        "errors": stream(&output.stderr),
    })
}
