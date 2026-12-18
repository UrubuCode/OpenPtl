//! Ponte entre a extensão do navegador e o OpenPtl.
//!
//! O navegador inicia este processo e conversa por stdin/stdout. Ele não toma
//! a trava de instância, não abre o diretório de dados e não conhece chave
//! nenhuma.
//!
//! PROTÓTIPO (etapa 1 do plano): responde um login fixo de teste, e só para
//! páginas em `localhost`. Na etapa 2 passa a repassar os pedidos ao
//! aplicativo aberto.

use std::io::{self, ErrorKind, Read, Write};

use serde::Deserialize;
use serde_json::{json, Value};

const PROTOCOL_VERSION: u32 = 1;
/// Teto de um pedido. Os nossos têm centenas de bytes; sem teto, um
/// comprimento forjado reservaria gigabytes.
const MAX_MESSAGE: usize = 64 * 1024;

const TEST_ID: &str = "teste-1";
const TEST_USER: &str = "usuario.teste";
const TEST_PASSWORD: &str = "senha-de-teste-123";

#[derive(Deserialize)]
struct Request {
    v: u32,
    id: String,
    tipo: String,
    #[serde(default)]
    origem: String,
    #[serde(default)]
    item: String,
}

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    while let Some(body) = read_frame(&mut input)? {
        write_frame(&mut output, &answer(&body))?;
    }
    Ok(())
}

/// Quadro: comprimento em 4 bytes, na ordem nativa, e JSON em UTF-8. `None`
/// quando o navegador fecha o canal entre duas mensagens.
fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0u8; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_ne_bytes(length) as usize;
    if length > MAX_MESSAGE {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "mensagem grande demais",
        ));
    }
    let mut body = vec![0u8; length];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

fn write_frame(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    let length = u32::try_from(body.len())
        .map_err(|_| io::Error::new(ErrorKind::InvalidData, "resposta grande demais"))?;
    output.write_all(&length.to_ne_bytes())?;
    output.write_all(&body)?;
    output.flush()
}

fn answer(body: &[u8]) -> Value {
    let Ok(request) = serde_json::from_slice::<Request>(body) else {
        return json!({ "v": PROTOCOL_VERSION, "tipo": "erro", "codigo": "pedido_invalido" });
    };
    let reply = |tipo: &str, dados: Value| json!({ "v": PROTOCOL_VERSION, "id": request.id, "tipo": tipo, "dados": dados });
    if request.v != PROTOCOL_VERSION {
        return reply("erro", json!({ "codigo": "versao_incompativel" }));
    }
    let matches = is_local_test_origin(&request.origem);
    match request.tipo.as_str() {
        "listar" if matches => reply(
            "logins",
            json!([{ "id": TEST_ID, "titulo": "Login de teste", "usuario": TEST_USER }]),
        ),
        "listar" => reply("logins", json!([])),
        // A origem é comparada de novo: ter listado não autoriza a senha.
        "segredo" if matches && request.item == TEST_ID => reply(
            "segredo",
            json!({ "usuario": TEST_USER, "senha": TEST_PASSWORD }),
        ),
        "segredo" => reply("erro", json!({ "codigo": "nao_encontrado" })),
        _ => reply("erro", json!({ "codigo": "tipo_desconhecido" })),
    }
}

/// `http://localhost` ou `http://127.0.0.1`, com ou sem porta numérica.
fn is_local_test_origin(origin: &str) -> bool {
    let Some(authority) = origin.strip_prefix("http://") else {
        return false;
    };
    let (host, port) = authority.split_once(':').unwrap_or((authority, "80"));
    matches!(host, "localhost" | "127.0.0.1") && port.parse::<u16>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(tipo: &str, origem: &str, item: &str) -> Value {
        let body = json!({ "v": 1, "id": "a", "tipo": tipo, "origem": origem, "item": item });
        answer(&serde_json::to_vec(&body).expect("pedido"))
    }

    #[test]
    fn a_frame_survives_the_round_trip() {
        let mut raw = Vec::new();
        write_frame(&mut raw, &json!({ "nome": "João" })).expect("escrever");
        let mut input = raw.as_slice();
        let body = read_frame(&mut input).expect("ler").expect("quadro");
        let value: Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(value["nome"], "João");
        assert!(read_frame(&mut input).expect("fim").is_none());
    }

    #[test]
    fn truncated_and_oversized_frames_are_refused() {
        let mut truncated = 10u32.to_ne_bytes().to_vec();
        truncated.extend_from_slice(b"abc");
        assert!(read_frame(&mut truncated.as_slice()).is_err());
        assert!(read_frame(&mut u32::MAX.to_ne_bytes().as_slice()).is_err());
    }

    #[test]
    fn the_secret_only_goes_to_a_local_page() {
        let local = "http://localhost:8765";
        assert_eq!(ask("listar", local, "")["dados"][0]["id"], TEST_ID);
        assert_eq!(
            ask("segredo", local, TEST_ID)["dados"]["senha"],
            TEST_PASSWORD
        );

        for other in [
            "https://exemplo.com",
            "http://localhost.atacante.org",
            "http://localhost:80@atacante.org",
            "http://127.0.0.1.atacante.org",
            "",
        ] {
            assert_eq!(ask("listar", other, "")["dados"], json!([]), "{other}");
            assert_eq!(ask("segredo", other, TEST_ID)["tipo"], "erro", "{other}");
        }
    }

    #[test]
    fn the_listing_never_carries_the_password() {
        let listing = ask("listar", "http://localhost", "").to_string();
        assert!(!listing.contains(TEST_PASSWORD));
    }

    #[test]
    fn garbage_and_unknown_requests_become_errors() {
        assert_eq!(answer(b"{")["tipo"], "erro");
        assert_eq!(ask("tudo", "http://localhost", "")["tipo"], "erro");
    }
}
