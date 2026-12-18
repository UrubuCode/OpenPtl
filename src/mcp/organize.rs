//! As ferramentas que organizam as conexões do cofre.

use serde_json::{json, Value};

/// Ferramentas que viram uma alteração do mesmo nome no aplicativo.
const CHANGES: [&str; 7] = [
    "salvar_conexao",
    "mover_conexoes",
    "excluir_conexoes",
    "criar_pasta",
    "alterar_pasta",
    "excluir_pasta",
    "limpar_conexoes",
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
                "readOnlyHint": name == "listar_conexoes",
                "destructiveHint": destructive,
            },
        })
    };
    vec![
        tool(
            "listar_conexoes",
            "Lista todas as conexões e pastas do cofre, liberadas ou não para conectar. Não traz \
             senhas, só se há credencial.",
            json!({}),
            &[],
        ),
        tool(
            "salvar_conexao",
            "Cria uma conexão, ou altera a do id informado; o que não vier fica como está. Não \
             aceita senha nem chave: o usuário as põe na janela.",
            json!({
                "id": text("Só para alterar."),
                "nome": text("Como aparece na lista."),
                "endereco": text("Host ou IP. Obrigatório ao criar."),
                "porta": { "type": "integer", "minimum": 1, "maximum": 65535 },
                "usuario": text("Usuário do SSH."),
                "pasta": path("Onde guardar; é criada se não existir."),
            }),
            &[],
        ),
        tool(
            "mover_conexoes",
            "Põe conexões numa pasta, criando a pasta se preciso.",
            json!({ "conexoes": ids, "pasta": path("O destino.") }),
            &["conexoes", "pasta"],
        ),
        tool(
            "excluir_conexoes",
            "Exclui conexões, com a senha guardada nelas. Não há como desfazer.",
            json!({ "conexoes": ids }),
            &["conexoes"],
        ),
        tool(
            "criar_pasta",
            "Cria uma pasta e as que faltarem acima dela.",
            json!({ "pasta": path("A pasta nova.") }),
            &["pasta"],
        ),
        tool(
            "alterar_pasta",
            "Muda o nome de uma pasta ou a põe dentro de outra, com tudo o que há nela.",
            json!({
                "pasta": path("A pasta de hoje."),
                "nome": text("O nome novo."),
                "dentro_de": path("A pasta que passa a contê-la."),
            }),
            &["pasta"],
        ),
        tool(
            "excluir_pasta",
            "Exclui só a pasta: o que está nela sobe um nível.",
            json!({ "pasta": path("A pasta.") }),
            &["pasta"],
        ),
        tool(
            "limpar_conexoes",
            "Exclui TODAS as conexões e pastas. Não há como desfazer: use só se o usuário pediu.",
            json!({}),
            &[],
        ),
        tool(
            "importar_termius",
            "Traz do Termius deste computador os servidores, chaves e pastas que faltam. Não \
             repete nem substitui. O Termius precisa estar fechado.",
            json!({}),
            &[],
        ),
    ]
}

pub(super) fn to_app(tool: &str, arguments: &Value) -> Option<Value> {
    match tool {
        "listar_conexoes" => Some(json!({ "tipo": "organizacao" })),
        "importar_termius" => Some(json!({ "tipo": "importar_termius" })),
        change if CHANGES.contains(&change) => {
            let mut fields = arguments.as_object().cloned().unwrap_or_default();
            fields.insert("acao".into(), json!(change));
            Some(json!({ "tipo": "alterar", "mudanca": fields }))
        }
        _ => None,
    }
}

pub(super) fn to_text(tool: &str, data: &Value) -> String {
    match tool {
        // Como JSON: nome e pasta são texto livre e não podem se confundir com
        // o resto da linha.
        "listar_conexoes" => data.to_string(),
        "salvar_conexao" => format!("Feito. Id: {}", data["id"].as_str().unwrap_or_default()),
        "importar_termius" => format!("Importado: {data}"),
        _ => "Feito.".into(),
    }
}
