//! Montagem e leitura de APDUs do app Ethereum.
//!
//! Formato público da Ledger: `CLA INS P1 P2 Lc dados`, e a resposta termina
//! em dois bytes de status (`0x9000` é sucesso).

use anyhow::{anyhow, Result};
use zeroize::Zeroizing;

pub(super) const CLA: u8 = 0xE0;
pub(super) const INS_GET_ADDRESS: u8 = 0x02;
pub(super) const INS_SIGN_PERSONAL_MESSAGE: u8 = 0x08;
pub(super) const P1_FIRST: u8 = 0x00;
pub(super) const P1_MORE: u8 = 0x80;

/// Tamanho máximo dos dados de cada APDU de assinatura. É o mesmo corte da
/// biblioteca oficial, que fica bem abaixo do teto de 255 do protocolo.
const SIGN_CHUNK: usize = 150;

/// Profundidade máxima que o app Ethereum aceita num caminho.
const MAX_PATH_DEPTH: usize = 10;

const HARDENED: u32 = 0x8000_0000;

/// Codifica um caminho BIP-32 (`44'/60'/7777'/0/0`, com ou sem `m/`): um byte
/// com a quantidade de níveis e cada nível em 4 bytes big-endian.
pub(super) fn encode_path(path: &str) -> Result<Vec<u8>> {
    let trimmed = path.trim();
    let body = trimmed.strip_prefix("m/").unwrap_or(trimmed);
    let parts: Vec<&str> = body.split('/').collect();
    if body.is_empty() || parts.len() > MAX_PATH_DEPTH {
        return Err(anyhow!("Caminho de derivação inválido"));
    }

    let mut out = Vec::with_capacity(1 + parts.len() * 4);
    out.push(parts.len() as u8);
    for part in parts {
        let (digits, hardened) = match part.strip_suffix('\'') {
            Some(digits) => (digits, true),
            None => (part, false),
        };
        let index: u32 = digits
            .parse()
            .ok()
            .filter(|index| index & HARDENED == 0)
            .filter(|_| digits.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or_else(|| anyhow!("Caminho de derivação inválido"))?;
        let index = if hardened { index | HARDENED } else { index };
        out.extend_from_slice(&index.to_be_bytes());
    }
    Ok(out)
}

pub(super) fn build(ins: u8, p1: u8, p2: u8, data: &[u8]) -> Result<Vec<u8>> {
    let len = u8::try_from(data.len()).map_err(|_| anyhow!("APDU longo demais"))?;
    let mut apdu = Vec::with_capacity(5 + data.len());
    apdu.extend_from_slice(&[CLA, ins, p1, p2, len]);
    apdu.extend_from_slice(data);
    Ok(apdu)
}

/// APDU que pede o endereço do caminho, sem confirmação no aparelho e sem
/// chain code.
pub(super) fn get_address(path: &str) -> Result<Vec<u8>> {
    build(INS_GET_ADDRESS, 0x00, 0x00, &encode_path(path)?)
}

/// APDUs do "personal sign": o primeiro leva caminho, tamanho da mensagem e o
/// começo dela; os seguintes (`P1 = 0x80`), só a continuação.
pub(super) fn sign_personal_message(path: &str, message: &[u8]) -> Result<Vec<Vec<u8>>> {
    if message.is_empty() {
        return Err(anyhow!("Mensagem vazia"));
    }
    let length = u32::try_from(message.len()).map_err(|_| anyhow!("Mensagem longa demais"))?;

    let mut first = encode_path(path)?;
    first.extend_from_slice(&length.to_be_bytes());
    let room = SIGN_CHUNK - first.len();
    let (head, rest) = message.split_at(room.min(message.len()));
    first.extend_from_slice(head);

    let mut apdus = vec![build(INS_SIGN_PERSONAL_MESSAGE, P1_FIRST, 0x00, &first)?];
    for chunk in rest.chunks(SIGN_CHUNK) {
        apdus.push(build(INS_SIGN_PERSONAL_MESSAGE, P1_MORE, 0x00, chunk)?);
    }
    Ok(apdus)
}

/// Separa o corpo da resposta do status e traduz os erros conhecidos.
///
/// O corpo nunca entra na mensagem de erro: ele pode ser a assinatura.
pub(super) fn payload(mut response: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>> {
    if response.len() < 2 {
        return Err(anyhow!("Resposta inválida do Ledger"));
    }
    let cut = response.len() - 2;
    let status = u16::from_be_bytes([response[cut], response[cut + 1]]);
    match status {
        0x9000 => {
            response.truncate(cut);
            Ok(response)
        }
        0x6985 => Err(anyhow!("Assinatura recusada no Ledger")),
        0x5515 | 0x6b0c => Err(anyhow!("O Ledger está bloqueado: digite o PIN")),
        0x6511 | 0x6e00 | 0x6e01 | 0x6d00 | 0x6d02 => Err(anyhow!("Abra o app Ethereum no Ledger")),
        other => Err(anyhow!("O Ledger respondeu com erro 0x{other:04x}")),
    }
}
