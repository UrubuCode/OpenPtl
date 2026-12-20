//! The two operations the vault uses from the Ethereum app.

use anyhow::{anyhow, Result};
use zeroize::Zeroizing;

use super::{apdu, Transport};

/// `r || s`, without the `v` byte.
const SIGNATURE_LEN: usize = 64;

/// Ethereum address of the path, as `0x…`. Does not ask for confirmation on the device.
pub fn address(transport: &mut dyn Transport, path: &str) -> Result<String> {
    let response = apdu::payload(transport.exchange(&apdu::get_address(path)?)?)?;

    // Response: [public key length][key][address length][ASCII address].
    let invalid = || anyhow!("Invalid response from the Ledger");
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

/// Asks for the "personal sign" of the message and returns `r || s`.
///
/// Blocks until the owner confirms or refuses on the device. The signature is
/// deterministic (RFC 6979): the same message on the same path always returns
/// the same bytes, and that is what allows using it as a key.
pub fn sign_personal_message(
    transport: &mut dyn Transport,
    path: &str,
    message: &str,
) -> Result<Zeroizing<[u8; SIGNATURE_LEN]>> {
    let mut response = Zeroizing::new(Vec::new());
    for apdu in apdu::sign_personal_message(path, message.as_bytes())? {
        response = apdu::payload(transport.exchange(&apdu)?)?;
    }

    // Response: [v][r 32][s 32].
    if response.len() != 1 + SIGNATURE_LEN {
        return Err(anyhow!("Invalid response from the Ledger"));
    }
    let mut signature = Zeroizing::new([0u8; SIGNATURE_LEN]);
    signature.copy_from_slice(&response[1..]);
    Ok(signature)
}
