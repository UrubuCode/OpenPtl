//! Conversa com o app Ethereum de um Ledger: APDU sobre HID.
//!
//! O cofre só precisa de duas coisas do aparelho: o endereço do caminho
//! reservado e um "personal sign" de uma mensagem de texto. Assinar mensagem
//! não move fundos, e o aparelho mostra o texto antes de o dono confirmar.
//!
//! O protocolo é Rust puro e não conhece USB: tudo passa pelo trait
//! [`Transport`]. A única implementação real usa `hidapi` e existe só no
//! computador; no Android e no iOS o transporte responde que o Ledger não
//! está disponível, e nada de `hidapi` entra na compilação.

mod apdu;
mod eth;
// No celular não há quem fatie pacotes: só o transporte HID usa isto.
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

/// Canal por onde um APDU vai e a resposta volta.
///
/// A resposta sai em `Zeroizing` porque pode ser a assinatura que abre o
/// cofre: ela não pode sobrar na memória depois de usada.
pub trait Transport: Send {
    fn exchange(&mut self, apdu: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// Há como falar com um Ledger nesta plataforma?
pub const fn transport_available() -> bool {
    cfg!(not(any(target_os = "android", target_os = "ios")))
}

/// Abre o Ledger conectado ao computador.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn open_transport() -> Result<Box<dyn Transport>> {
    Ok(Box::new(hid::HidTransport::open()?))
}

/// No celular não há transporte: USB-OTG e Bluetooth pedem código nativo de
/// cada sistema, que este binário não tem.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn open_transport() -> Result<Box<dyn Transport>> {
    Err(anyhow::anyhow!("Ledger indisponível nesta plataforma"))
}
