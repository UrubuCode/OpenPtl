//! Conversation with the Ethereum app of a Ledger: APDU over HID.
//!
//! The vault only needs two things from the device: the address of the reserved
//! path and a "personal sign" of a text message. Signing a message
//! does not move funds, and the device shows the text before the owner confirms.
//!
//! The protocol is pure Rust and knows no USB: everything goes through the trait
//! [`Transport`]. The only real implementation uses `hidapi` and exists only on the
//! computer; on Android and iOS the transport answers that the Ledger is not
//! available, and no `hidapi` enters the compilation.

mod apdu;
mod eth;
// On a phone there is nobody to slice packets: only the HID transport uses this.
#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
mod frame;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod hid;

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;

use anyhow::Result;
use zeroize::Zeroizing;

pub use eth::{address, sign_personal_message};

/// Channel through which an APDU goes and the response comes back.
///
/// The response comes out in `Zeroizing` because it may be the signature that opens the
/// vault: it must not be left over in memory after being used.
pub trait Transport: Send {
    fn exchange(&mut self, apdu: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// Is there a way to talk to a Ledger on this platform?
pub const fn transport_available() -> bool {
    cfg!(not(any(target_os = "android", target_os = "ios")))
}

/// Opens the Ledger connected to the computer.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn open_transport() -> Result<Box<dyn Transport>> {
    Ok(Box::new(hid::HidTransport::open()?))
}

/// On a phone there is no transport: USB-OTG and Bluetooth need native code for
/// each system, which this binary does not have.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn open_transport() -> Result<Box<dyn Transport>> {
    Err(anyhow::anyhow!("Ledger unavailable on this platform"))
}
