//! Building and reading APDUs of the Ethereum app.
//!
//! Ledger's public format: `CLA INS P1 P2 Lc data`, and the response ends
//! in two status bytes (`0x9000` is success).

use anyhow::{anyhow, Result};
use zeroize::Zeroizing;

pub(super) const CLA: u8 = 0xE0;
pub(super) const INS_GET_ADDRESS: u8 = 0x02;
pub(super) const INS_SIGN_PERSONAL_MESSAGE: u8 = 0x08;
pub(super) const P1_FIRST: u8 = 0x00;
pub(super) const P1_MORE: u8 = 0x80;

/// Maximum size of the data of each signing APDU. It is the same cut as the
/// official library, which stays well below the protocol's ceiling of 255.
const SIGN_CHUNK: usize = 150;

/// Maximum depth the Ethereum app accepts in a path.
const MAX_PATH_DEPTH: usize = 10;

const HARDENED: u32 = 0x8000_0000;

/// Encodes a BIP-32 path (`44'/60'/7777'/0/0`, with or without `m/`): one byte
/// with the number of levels and each level in 4 big-endian bytes.
pub(super) fn encode_path(path: &str) -> Result<Vec<u8>> {
    let trimmed = path.trim();
    let body = trimmed.strip_prefix("m/").unwrap_or(trimmed);
    let parts: Vec<&str> = body.split('/').collect();
    if body.is_empty() || parts.len() > MAX_PATH_DEPTH {
        return Err(anyhow!("Invalid derivation path"));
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
            .ok_or_else(|| anyhow!("Invalid derivation path"))?;
        let index = if hardened { index | HARDENED } else { index };
        out.extend_from_slice(&index.to_be_bytes());
    }
    Ok(out)
}

pub(super) fn build(ins: u8, p1: u8, p2: u8, data: &[u8]) -> Result<Vec<u8>> {
    let len = u8::try_from(data.len()).map_err(|_| anyhow!("APDU too long"))?;
    let mut apdu = Vec::with_capacity(5 + data.len());
    apdu.extend_from_slice(&[CLA, ins, p1, p2, len]);
    apdu.extend_from_slice(data);
    Ok(apdu)
}

/// APDU that asks for the address of the path, without confirmation on the device and without
/// chain code.
pub(super) fn get_address(path: &str) -> Result<Vec<u8>> {
    build(INS_GET_ADDRESS, 0x00, 0x00, &encode_path(path)?)
}

/// "Personal sign" APDUs: the first carries the path, the message length and the
/// start of it; the following ones (`P1 = 0x80`), only the continuation.
pub(super) fn sign_personal_message(path: &str, message: &[u8]) -> Result<Vec<Vec<u8>>> {
    if message.is_empty() {
        return Err(anyhow!("Empty message"));
    }
    let length = u32::try_from(message.len()).map_err(|_| anyhow!("Message too long"))?;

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

/// Separates the response body from the status and translates the known errors.
///
/// The body never enters the error message: it may be the signature.
pub(super) fn payload(mut response: Zeroizing<Vec<u8>>) -> Result<Zeroizing<Vec<u8>>> {
    if response.len() < 2 {
        return Err(anyhow!("Invalid response from the Ledger"));
    }
    let cut = response.len() - 2;
    let status = u16::from_be_bytes([response[cut], response[cut + 1]]);
    match status {
        0x9000 => {
            response.truncate(cut);
            Ok(response)
        }
        0x6985 => Err(anyhow!("Signature rejected on the Ledger")),
        0x5515 | 0x6b0c => Err(anyhow!("The Ledger is locked: enter the PIN")),
        0x6511 | 0x6e00 | 0x6e01 | 0x6d00 | 0x6d02 => {
            Err(anyhow!("Open the Ethereum app on the Ledger"))
        }
        other => Err(anyhow!("The Ledger answered with error 0x{other:04x}")),
    }
}
