use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

use super::*;

/// Both sides of the bridge: the AI and a fake application.
struct World {
    to_bridge: DuplexStream,
    from_bridge: Lines<BufReader<DuplexStream>>,
    /// Channels the bridge opened with the application.
    dialed: mpsc::UnboundedReceiver<DuplexStream>,
    bridge: tokio::task::JoinHandle<io::Result<()>>,
}

impl World {
    fn new(app_open: bool) -> Self {
        let (to_bridge, input) = tokio::io::duplex(1 << 20);
        let (output, from_bridge) = tokio::io::duplex(1 << 20);
        let (hand, dialed) = mpsc::unbounded_channel();
        let bridge = tokio::spawn(serve(
            BufReader::new(input),
            output,
            move || {
                let hand = hand.clone();
                async move {
                    if !app_open {
                        return Err(io::ErrorKind::NotFound.into());
                    }
                    let (ours, theirs) = tokio::io::duplex(1 << 20);
                    let _ = hand.send(theirs);
                    Ok(ours)
                }
            },
            None,
        ));
        Self {
            to_bridge,
            from_bridge: BufReader::new(from_bridge).lines(),
            dialed,
            bridge,
        }
    }

    async fn say(&mut self, message: Value) {
        let line = format!("{message}\n");
        let sent = self.to_bridge.write_all(line.as_bytes()).await;
        sent.expect("enviar");
    }

    async fn hear(&mut self) -> Value {
        let line = within(self.from_bridge.next_line()).await;
        let line = line.expect("ler").expect("linha");
        serde_json::from_str(&line).expect("only protocol on stdout")
    }

    async fn request(&mut self, id: u64, method: &str, params: Value) {
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.say(message).await;
    }

    async fn call(&mut self, id: u64, tool: &str, arguments: Value) {
        let params = json!({ "name": tool, "arguments": arguments });
        self.request(id, "tools/call", params).await;
    }

    async fn app(&mut self) -> FakeApp {
        let stream = within(self.dialed.recv()).await.expect("canal");
        let mut app = FakeApp {
            stream: BufReader::new(stream),
            hello: Value::Null,
        };
        app.hello = within(app.read()).await.expect("cumprimento");
        // The bridge now names a key and has to prove it. The nonce here
        // is fixed rather than random: this stands in for the application,
        // and what is being tested is that the bridge answers at all.
        let nonce = "00".repeat(crate::libs::app_identity::NONCE_BYTES);
        app.write(json!({ "kind": "challenge", "nonce": nonce }))
            .await;
        let proof = within(app.read()).await.expect("prova");
        assert_eq!(proof["kind"], "proof");
        assert!(
            crate::libs::app_identity::proves(
                app.hello["key"].as_str().expect("a chave anunciada"),
                &crate::libs::app_identity::unhex(&nonce).expect("hex"),
                proof["signature"].as_str().expect("a assinatura"),
            ),
            "a ponte anunciou uma chave que nao assina",
        );
        app.write(json!({ "kind": "hello" })).await;
        app
    }
}

async fn within<T>(work: impl std::future::Future<Output = T>) -> T {
    let done = tokio::time::timeout(Duration::from_secs(5), work).await;
    done.expect("tempo esgotado")
}

struct FakeApp {
    stream: BufReader<DuplexStream>,
    hello: Value,
}

impl FakeApp {
    async fn read(&mut self) -> Option<Value> {
        let mut line = String::new();
        let size = within(self.stream.read_line(&mut line)).await.expect("ler");
        (size > 0).then(|| serde_json::from_str(&line).expect("json"))
    }

    async fn write(&mut self, message: Value) {
        let line = format!("{message}\n");
        let sent = self.stream.write_all(line.as_bytes()).await;
        sent.expect("responder");
    }
}

fn text(answer: &Value) -> &str {
    let content = &answer["result"]["content"][0]["text"];
    content.as_str().unwrap_or_else(|| panic!("{answer}"))
}

#[tokio::test]
async fn the_greeting_the_tools_and_the_errors_follow_the_standard() {
    let mut world = World::new(false);
    let hello = |version: &str| json!({ "protocolVersion": version, "capabilities": {} });
    world.request(1, "initialize", hello("2024-11-05")).await;
    let answer = world.hear().await;
    assert_eq!(answer["result"]["protocolVersion"], "2024-11-05");
    assert!(answer["result"]["capabilities"]["tools"].is_object());
    world.request(2, "initialize", hello("1999-01-01")).await;
    assert_eq!(
        world.hear().await["result"]["protocolVersion"],
        "2025-11-25"
    );

    // Notifications have no reply: the next line is already the ping's.
    world
        .say(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;
    world.request(3, "ping", json!({})).await;
    assert_eq!(
        world.hear().await,
        json!({ "jsonrpc": "2.0", "id": 3, "result": {} })
    );

    world.request(4, "tools/list", json!({})).await;
    let tools = world.hear().await["result"]["tools"].take();
    let tools = tools.as_array().expect("lista");
    let names: Vec<_> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    // The four a client sees first, in order. The rest is asserted by
    // presence and not by position: a prefix check turns every new tool
    // into a failing test that says nothing about what broke.
    let first = ["list_servers", "connect", "execute", "request_access"];
    assert_eq!(names[..4], first);
    for tool in [
        "disconnect",
        "list_files",
        "read_file",
        "write_file",
        "set_permissions",
        "copy_file",
    ] {
        assert!(names.contains(&tool), "falta {tool}: {names:?}");
    }
    assert_eq!(names.len(), 23);
    for name in &names {
        assert!(protocol::to_app(name, &json!({})).is_some(), "{name}");
    }
    let moved = protocol::to_app(
        "move_connections",
        &json!({ "connections": ["a"], "action": "x" }),
    );
    let moved = moved.expect("request");
    assert_eq!(moved["change"]["action"], "move_connections");
    assert_eq!(moved["change"]["connections"][0], "a");
    assert!(tools
        .iter()
        .all(|tool| tool["inputSchema"]["type"] == "object"));

    world.request(5, "resources/list", json!({})).await;
    assert_eq!(world.hear().await["error"]["code"], -32601);
    world.call(6, "apagar_tudo", json!({})).await;
    assert_eq!(world.hear().await["error"]["code"], -32602);
    world
        .to_bridge
        .write_all(b"isto nao e json\n")
        .await
        .expect("the rubbish");
    assert_eq!(world.hear().await["error"]["code"], -32700);
}

#[tokio::test]
async fn without_the_app_the_answer_says_what_to_do() {
    let mut world = World::new(false);
    world.call(1, "list_servers", json!({})).await;
    let answer = world.hear().await;
    assert_eq!(answer["result"]["isError"], true);
    assert!(text(&answer).contains("open the application"));
}

#[tokio::test]
async fn calls_run_side_by_side_and_come_back_with_their_own_answer() {
    let mut world = World::new(true);
    let hello = json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" } });
    world.request(1, "initialize", hello).await;
    world.hear().await;
    world
        .call(
            2,
            "execute",
            json!({ "connection": "c", "command": "df", "timeout_seconds": 5 }),
        )
        .await;
    let mut app = world.app().await;
    assert_eq!(app.hello["agent"], "claude-code");
    world.call(3, "list_servers", json!({})).await;
    let first = app.read().await.expect("request");
    let second = app.read().await.expect("request");
    assert_eq!(
        (&first["command"], &first["timeout"]),
        (&json!("df"), &json!(5))
    );
    assert_eq!(second["kind"], "list");

    let servers = json!({ "servers": [{ "id": "a", "name": "Loja" }] });
    app.write(json!({ "id": second["id"], "data": servers }))
        .await;
    let answer = world.hear().await;
    assert_eq!((answer["id"].as_u64(), text(&answer)), (Some(3), "a  Loja"));
    let done = json!({
        "result": "finished with code 1",
        "output": { "text": "one" }, "errors": { "text": "two" },
    });
    app.write(json!({ "id": first["id"], "data": done })).await;
    let answer = world.hear().await;
    assert_eq!(answer["id"], 2);
    let expected = "Result: finished with code 1\n\n--- output ---\none\n\n--- errors ---\ntwo";
    assert_eq!(text(&answer), expected);
}

#[tokio::test]
async fn a_refusal_is_an_answer_and_a_cancelled_call_has_none() {
    let mut world = World::new(true);
    world.call(1, "connect", json!({ "server": "a" })).await;
    let mut app = world.app().await;
    let asked = app.read().await.expect("request");
    app.write(json!({ "id": asked["id"], "error": "The user refused." }))
        .await;
    let answer = world.hear().await;
    assert_eq!(answer["result"]["isError"], true);
    assert_eq!(text(&answer), "The user refused.");

    // Too large never leaves the bridge, and the channel stays up.
    let huge = json!({ "connection": "c", "command": "x".repeat(70_000) });
    world.call(9, "execute", huge).await;
    assert!(text(&world.hear().await).contains("too large"));

    world.call(2, "connect", json!({ "server": "a" })).await;
    let asked = app.read().await.expect("request");
    let cancel = json!({ "method": "notifications/cancelled", "params": { "requestId": 2 } });
    world.say(cancel).await;
    let told = app.read().await.expect("notice");
    assert_eq!(told, json!({ "kind": "cancel", "target": asked["id"] }));
    world.request(3, "ping", json!({})).await;
    assert_eq!(
        world.hear().await["id"],
        3,
        "a cancelled call does not reply"
    );
}

#[tokio::test]
async fn the_bridge_survives_the_app_and_leaves_with_the_ai() {
    let mut world = World::new(true);
    world.call(1, "list_servers", json!({})).await;
    let mut app = world.app().await;
    app.read().await.expect("request");
    drop(app);
    assert!(text(&world.hear().await).contains("closed before answering"));

    // The application reopened.
    world.call(2, "list_servers", json!({})).await;
    let mut app = world.app().await;
    app.read().await.expect("request");
    // The AI closed: the application sees the channel drop.
    world.to_bridge.shutdown().await.expect("close");
    while app.read().await.is_some() {}
    within(world.bridge)
        .await
        .expect("task")
        .expect("clean exit");
}

/// The built-in greeting: `hello` straight away, with no challenge.
///
/// This is what every real run does in a development build, where the
/// bridge and the application are the same executable and OpenPtl
/// recognises it by asking the operating system. The bridge demanded a
/// challenge regardless, so every call failed -- with a message about
/// versions, which sent the user to redo a registration that could not
/// have fixed it. The tests missed it because they only ever played the
/// side that sends a challenge.
#[tokio::test]
async fn the_bridge_accepts_a_greeting_with_no_challenge() {
    let mut world = World::new(true);
    world
        .request(1, "initialize", json!({ "protocolVersion": "2024-11-05" }))
        .await;
    // The channel is dialed by the first call, not by the greeting.
    world.call(2, "list_servers", json!({})).await;

    let stream = within(world.dialed.recv()).await.expect("canal");
    let mut app = FakeApp {
        stream: BufReader::new(stream),
        hello: Value::Null,
    };
    app.hello = within(app.read()).await.expect("cumprimento");
    assert_eq!(app.hello["kind"], "hello");
    // No challenge: straight to the end of the greeting.
    app.write(json!({ "kind": "hello" })).await;

    let asked = within(app.read()).await.expect("pedido");
    assert_eq!(asked["kind"], "list", "a ponte nao seguiu depois do hello");
}

/// Every SFTP tool reaches the application as one `files` request.
///
/// The shape matters: `path` and the verb's own fields are folded into
/// the same object, and a `null` must never be sent where the key was
/// simply absent -- the application reads `offset` and `last` with
/// `serde(default)`, and a literal null fails to deserialize there while
/// a missing key is fine.
#[test]
fn the_file_tools_become_one_request_with_no_nulls() {
    let asked = json!({ "connection": "c1", "path": "/srv/app.conf" });
    let request = protocol::to_app("read_file", &asked).expect("a rota existe");
    assert_eq!(request["kind"], "files");
    assert_eq!(request["action"], "read");
    assert_eq!(request["path"], "/srv/app.conf");
    assert!(
        request.get("offset").is_none(),
        "offset ausente virou null: {request}",
    );

    let asked = json!({ "connection": "c1", "path": "/srv/a", "data": "AA==", "last": true });
    let request = protocol::to_app("write_file", &asked).expect("a rota existe");
    assert_eq!(request["action"], "write");
    assert_eq!(request["data"], "AA==");
    assert_eq!(request["last"], true);
    assert!(request.get("offset").is_none());

    // A verb with no `path` of its own must not carry a null one.
    let asked = json!({ "connection": "c1", "from": "/a", "to": "/b" });
    let request = protocol::to_app("rename_path", &asked).expect("a rota existe");
    assert_eq!(request["action"], "rename");
    assert_eq!(request["from"], "/a");
    assert!(request.get("path").is_none(), "{request}");
}
