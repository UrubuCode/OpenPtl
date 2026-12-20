//! As ferramentas que organizam as conexões do cofre.

use serde_json::{json, Value};

/// Ferramentas que viram uma alteração do mesmo nome no aplicativo.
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
            "description": format!("{description} Caminho da raiz para dentro, como [\"Clientes\", \"Marke\"]; [] é a raiz."),
        })
    };
    let ids = json!({
        "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 500,
        "description": "Ids vindos de listar_conexoes.",
    });
    let text = |description: &str| json!({ "type": "string", "description": description });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        let destructive = name.starts_with("excluir") || name.starts_with("limpar");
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
            "Lista todas as conexões e grupos do cofre, liberadas ou não para conectar. Não traz \
             senhas, só se há credencial.",
            json!({}),
            &[],
        ),
        tool(
            "save_connection",
            "Cria uma conexão, ou altera a do id informado; o que não vier fica como está. Não \
             aceita senha nem chave: o usuário as põe na janela.",
            json!({
                "id": text("Só para alterar."),
                "name": text("Como aparece na lista."),
                "address": text("Host ou IP. Obrigatório ao criar."),
                "port": { "type": "integer", "minimum": 1, "maximum": 65535 },
                "username": text("Usuário do SSH."),
                "group": path("Onde guardar; é criado se não existir."),
            }),
            &[],
        ),
        tool(
            "move_connections",
            "Põe conexões num grupo, criando o grupo se preciso.",
            json!({ "connections": ids, "group": path("O destino.") }),
            &["connections", "group"],
        ),
        tool(
            "delete_connections",
            "Exclui conexões, com a senha guardada nelas. Não há como desfazer.",
            json!({ "connections": ids }),
            &["connections"],
        ),
        tool(
            "create_group",
            "Cria um grupo e os que faltarem acima dele.",
            json!({ "group": path("O grupo nova.") }),
            &["group"],
        ),
        tool(
            "edit_group",
            "Muda o nome de um grupo ou o põe dentro de outro, com tudo o que há nele.",
            json!({
                "group": path("O grupo de agora."),
                "name": text("O nome novo."),
                "inside": path("O grupo que passa a contê-lo."),
            }),
            &["group"],
        ),
        tool(
            "delete_group",
            "Exclui só o grupo: o que está nele sobe um nível.",
            json!({ "group": path("O grupo.") }),
            &["group"],
        ),
        tool(
            "clear_connections",
            "Exclui TODAS as conexões e grupos. Não há como desfazer: use só se o usuário pediu.",
            json!({}),
            &[],
        ),
        tool(
            "import_termius",
            "Traz do Termius deste computador os servidores, chaves e grupos que faltam. Não \
             repete nem substitui. O Termius precisa estar fechado.",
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
        // Como JSON: nome e grupo são texto livre e não podem se confundir com
        // o resto da linha.
        "list_connections" => data.to_string(),
        "save_connection" => format!("Feito. Id: {}", data["id"].as_str().unwrap_or_default()),
        "import_termius" => format!("Importado: {data}"),
        _ => "Feito.".into(),
    }
}
