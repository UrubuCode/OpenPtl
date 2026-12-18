//! O que o aplicativo e a ponte do navegador precisam combinar: o formato do
//! quadro e o endereço do canal local.
//!
//! Compilado nos dois binários. Só depende da biblioteca padrão e do resumo,
//! para a ponte continuar sem conhecer o cofre.

use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

pub const PROTOCOL_VERSION: u32 = 1;
/// Teto de uma mensagem. As nossas têm centenas de bytes; sem teto, um
/// comprimento forjado reservaria gigabytes.
pub const MAX_MESSAGE: usize = 64 * 1024;

/// Endereço do canal do aplicativo que usa este diretório de dados.
///
/// Deriva do mesmo diretório que a trava de instância protege: uma instância,
/// um canal. No Windows os pipes vivem num espaço de nomes único, daí o resumo.
pub fn channel_path(storage_root: &Path) -> PathBuf {
    named_channel(storage_root, "browser")
}

/// Versão do que se fala no canal da IA, em `backend/agent/server.rs`.
#[allow(dead_code)] // A ponte do navegador compila este arquivo e não a usa.
pub const AGENT_PROTOCOL_VERSION: u32 = 1;

/// Canal separado do da extensão, com o mesmo cuidado de endereço.
#[allow(dead_code)]
pub fn agent_channel_path(storage_root: &Path) -> PathBuf {
    named_channel(storage_root, "agent")
}

#[cfg(windows)]
fn named_channel(storage_root: &Path, kind: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(storage_root.to_string_lossy().to_lowercase().as_bytes());
    let name: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    PathBuf::from(format!(r"\\.\pipe\openptl-{kind}-{name}"))
}

#[cfg(not(windows))]
fn named_channel(storage_root: &Path, kind: &str) -> PathBuf {
    storage_root.join(format!("{kind}.sock"))
}

/// Quadro do navegador: comprimento em 4 bytes, na ordem nativa, e JSON em
/// UTF-8. `None` quando o outro lado fecha entre duas mensagens.
pub fn read_frame(input: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0u8; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut body = vec![0u8; frame_length(length)?];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

pub fn write_frame(output: &mut impl Write, body: &[u8]) -> io::Result<()> {
    output.write_all(&frame(body)?)?;
    output.flush()
}

pub fn frame_length(prefix: [u8; 4]) -> io::Result<usize> {
    let length = u32::from_ne_bytes(prefix) as usize;
    if length > MAX_MESSAGE {
        return Err(too_big());
    }
    Ok(length)
}

/// Prefixo e corpo num só bloco, para sair numa escrita.
pub fn frame(body: &[u8]) -> io::Result<Vec<u8>> {
    if body.len() > MAX_MESSAGE {
        return Err(too_big());
    }
    let mut framed = Vec::with_capacity(4 + body.len());
    framed.extend_from_slice(&(body.len() as u32).to_ne_bytes());
    framed.extend_from_slice(body);
    Ok(framed)
}

fn too_big() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "mensagem grande demais")
}

/// Resposta a um pedido, no envelope do protocolo.
pub fn reply(id: &str, tipo: &str, dados: Value) -> Value {
    serde_json::json!({ "v": PROTOCOL_VERSION, "id": id, "tipo": tipo, "dados": dados })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_survives_the_round_trip() {
        let mut raw = Vec::new();
        write_frame(&mut raw, "João".as_bytes()).expect("escrever");
        let mut input = raw.as_slice();
        let body = read_frame(&mut input).expect("ler").expect("quadro");
        assert_eq!(body, "João".as_bytes());
        assert!(read_frame(&mut input).expect("fim").is_none());
    }

    #[test]
    fn truncated_and_oversized_frames_are_refused() {
        let mut truncated = 10u32.to_ne_bytes().to_vec();
        truncated.extend_from_slice(b"abc");
        assert!(read_frame(&mut truncated.as_slice()).is_err());
        assert!(read_frame(&mut u32::MAX.to_ne_bytes().as_slice()).is_err());
        assert!(frame(&vec![0; MAX_MESSAGE + 1]).is_err());
    }

    #[test]
    fn each_data_dir_has_its_own_channel() {
        let one = channel_path(Path::new("dados-a"));
        assert_eq!(one, channel_path(Path::new("dados-a")));
        assert_ne!(one, channel_path(Path::new("dados-b")));
    }
}
