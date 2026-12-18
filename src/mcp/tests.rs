use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

use super::*;

/// Os dois lados da ponte: a IA e um aplicativo de mentira.
struct World {
    to_bridge: DuplexStream,
    from_bridge: Lines<BufReader<DuplexStream>>,
    /// Canais que a ponte abriu com o aplicativo.
    dialed: mpsc::UnboundedReceiver<DuplexStream>,
    bridge: tokio::task::JoinHandle<io::Result<()>>,
}

impl World {
    fn new(app_open: bool) -> Self {
        let (to_bridge, input) = tokio::io::duplex(1 << 20);
        let (output, from_bridge) = tokio::io::duplex(1 << 20);
        let (hand, dialed) = mpsc::unbounded_channel();
        let bridge = tokio::spawn(serve(BufReader::new(input), output, move || {
            let hand = hand.clone();
            async move {
                if !app_open {
                    return Err(io::ErrorKind::NotFound.into());
                }
                let (ours, theirs) = tokio::io::duplex(1 << 20);
                let _ = hand.send(theirs);
                Ok(ours)
            }
        }));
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
        serde_json::from_str(&line).expect("só protocolo em stdout")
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
        app.write(json!({ "tipo": "ola" })).await;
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

    // Avisos não têm resposta: a próxima linha já é a do ping.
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
    let expected = ["listar_servidores", "conectar", "executar", "desconectar"];
    assert_eq!(names[..4], expected);
    assert_eq!(names.len(), 13);
    for name in &names {
        assert!(protocol::to_app(name, &json!({})).is_some(), "{name}");
    }
    let moved = protocol::to_app("mover_conexoes", &json!({ "conexoes": ["a"], "acao": "x" }));
    let moved = moved.expect("pedido");
    assert_eq!(moved["mudanca"]["acao"], "mover_conexoes");
    assert_eq!(moved["mudanca"]["conexoes"][0], "a");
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
        .expect("lixo");
    assert_eq!(world.hear().await["error"]["code"], -32700);
}

#[tokio::test]
async fn without_the_app_the_answer_says_what_to_do() {
    let mut world = World::new(false);
    world.call(1, "listar_servidores", json!({})).await;
    let answer = world.hear().await;
    assert_eq!(answer["result"]["isError"], true);
    assert!(text(&answer).contains("abrir o aplicativo"));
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
            "executar",
            json!({ "conexao": "c", "comando": "df", "prazo_segundos": 5 }),
        )
        .await;
    let mut app = world.app().await;
    assert_eq!(app.hello["agente"], "claude-code");
    world.call(3, "listar_servidores", json!({})).await;
    let first = app.read().await.expect("pedido");
    let second = app.read().await.expect("pedido");
    assert_eq!(
        (&first["comando"], &first["prazo"]),
        (&json!("df"), &json!(5))
    );
    assert_eq!(second["tipo"], "listar");

    let servers = json!({ "servidores": [{ "id": "a", "nome": "Loja" }] });
    app.write(json!({ "id": second["id"], "dados": servers }))
        .await;
    let answer = world.hear().await;
    assert_eq!((answer["id"].as_u64(), text(&answer)), (Some(3), "a  Loja"));
    let done = json!({
        "resultado": "terminou com código 1",
        "saida": { "texto": "um" }, "erros": { "texto": "dois" },
    });
    app.write(json!({ "id": first["id"], "dados": done })).await;
    let answer = world.hear().await;
    assert_eq!(answer["id"], 2);
    let expected = "Resultado: terminou com código 1\n\n--- saída ---\num\n\n--- erros ---\ndois";
    assert_eq!(text(&answer), expected);
}

#[tokio::test]
async fn a_refusal_is_an_answer_and_a_cancelled_call_has_none() {
    let mut world = World::new(true);
    world.call(1, "conectar", json!({ "servidor": "a" })).await;
    let mut app = world.app().await;
    let asked = app.read().await.expect("pedido");
    app.write(json!({ "id": asked["id"], "erro": "O usuário recusou." }))
        .await;
    let answer = world.hear().await;
    assert_eq!(answer["result"]["isError"], true);
    assert_eq!(text(&answer), "O usuário recusou.");

    // Grande demais nem sai da ponte, e o canal segue de pé.
    let huge = json!({ "conexao": "c", "comando": "x".repeat(70_000) });
    world.call(9, "executar", huge).await;
    assert!(text(&world.hear().await).contains("grande demais"));

    world.call(2, "conectar", json!({ "servidor": "a" })).await;
    let asked = app.read().await.expect("pedido");
    let cancel = json!({ "method": "notifications/cancelled", "params": { "requestId": 2 } });
    world.say(cancel).await;
    let told = app.read().await.expect("aviso");
    assert_eq!(told, json!({ "tipo": "cancelar", "alvo": asked["id"] }));
    world.request(3, "ping", json!({})).await;
    assert_eq!(world.hear().await["id"], 3, "o cancelado não responde");
}

#[tokio::test]
async fn the_bridge_survives_the_app_and_leaves_with_the_ai() {
    let mut world = World::new(true);
    world.call(1, "listar_servidores", json!({})).await;
    let mut app = world.app().await;
    app.read().await.expect("pedido");
    drop(app);
    assert!(text(&world.hear().await).contains("fechou antes de responder"));

    // O aplicativo reabriu.
    world.call(2, "listar_servidores", json!({})).await;
    let mut app = world.app().await;
    app.read().await.expect("pedido");
    // A IA fechou: o aplicativo vê o canal cair.
    world.to_bridge.shutdown().await.expect("fechar");
    while app.read().await.is_some() {}
    within(world.bridge)
        .await
        .expect("tarefa")
        .expect("saída limpa");
}
