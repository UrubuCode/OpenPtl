//! As duas operações que o cofre usa do app Ethereum.

use anyhow::{anyhow, Result};
use zeroize::Zeroizing;

use super::{apdu, Transport};

/// `r || s`, sem o byte `v`.
const SIGNATURE_LEN: usize = 64;

/// Endereço Ethereum do caminho, como `0x…`. Não pede confirmação no aparelho.
pub fn address(transport: &mut dyn Transport, path: &str) -> Result<String> {
    let response = apdu::payload(transport.exchange(&apdu::get_address(path)?)?)?;

    // Resposta: [tam. da chave pública][chave][tam. do endereço][endereço ASCII].
    let invalid = || anyhow!("Resposta inválida do Ledger");
    let key_len = *response.first().ok_or_else(invalid)? as usize;
    let address_len = *response.get(1 + key_len).ok_or_else(invalid)? as usize;
    let start = 2 + key_len;
    let raw = response
        .get(start..start + address_len)
        .ok_or_else(invalid)?;
    if raw.len() != 40 || !raw.iter().all(u8::is_ascii_hexdigit) {
        return Err(invalid());
    }
    Ok(format!("0x{}", String::from_utf8_lossy(raw)))
}

/// Pede o "personal sign" da mensagem e devolve `r || s`.
///
/// Bloqueia até o dono confirmar ou recusar no aparelho. A assinatura é
/// determinística (RFC 6979): a mesma mensagem no mesmo caminho devolve sempre
/// os mesmos bytes, e é isso que permite usá-la como chave.
pub fn sign_personal_message(
    transport: &mut dyn Transport,
    path: &str,
    message: &str,
) -> Result<Zeroizing<[u8; SIGNATURE_LEN]>> {
    let mut response = Zeroizing::new(Vec::new());
    for apdu in apdu::sign_personal_message(path, message.as_bytes())? {
        response = apdu::payload(transport.exchange(&apdu)?)?;
    }

    // Resposta: [v][r 32][s 32].
    if response.len() != 1 + SIGNATURE_LEN {
        return Err(anyhow!("Resposta inválida do Ledger"));
    }
    let mut signature = Zeroizing::new([0u8; SIGNATURE_LEN]);
    signature.copy_from_slice(&response[1..]);
    Ok(signature)
}
