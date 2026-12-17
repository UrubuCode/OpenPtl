//! Ledger de mentira para os testes: entende os dois APDUs que o cofre usa e
//! devolve sempre a mesma assinatura, como o aparelho real faz para a mesma
//! mensagem.

use anyhow::Result;
use zeroize::Zeroizing;

use super::apdu::{INS_GET_ADDRESS, INS_SIGN_PERSONAL_MESSAGE, P1_FIRST};
use super::Transport;

pub(crate) const FAKE_ADDRESS: &str = "0x00112233445566778899aabbccddeeff00112233";

pub(crate) struct FakeLedger {
    signature: [u8; 64],
    /// Status devolvido no lugar da assinatura, para simular recusa.
    pub(crate) sign_status: Option<u16>,
    /// Mensagens que o "aparelho" assinou, na ordem.
    pub(crate) signed: Vec<String>,
    pending: Vec<u8>,
    remaining: usize,
}

impl FakeLedger {
    pub(crate) fn new(seed: u8) -> Self {
        Self {
            signature: [seed; 64],
            sign_status: None,
            signed: Vec::new(),
            pending: Vec::new(),
            remaining: 0,
        }
    }

    fn address_response() -> Vec<u8> {
        let mut out = vec![65u8];
        out.extend_from_slice(&[4u8; 65]);
        out.push(40);
        out.extend_from_slice(&FAKE_ADDRESS.as_bytes()[2..]);
        out.extend_from_slice(&[0x90, 0x00]);
        out
    }

    fn sign(&mut self, p1: u8, data: &[u8]) -> Vec<u8> {
        let body = if p1 == P1_FIRST {
            let path_len = 1 + data[0] as usize * 4;
            let length: [u8; 4] = data[path_len..path_len + 4].try_into().expect("tamanho");
            self.remaining = u32::from_be_bytes(length) as usize;
            self.pending.clear();
            &data[path_len + 4..]
        } else {
            data
        };
        self.pending.extend_from_slice(body);
        self.remaining -= body.len();
        if self.remaining > 0 {
            return vec![0x90, 0x00];
        }
        if let Some(status) = self.sign_status {
            return status.to_be_bytes().to_vec();
        }

        let message = String::from_utf8(std::mem::take(&mut self.pending)).expect("utf-8");
        self.signed.push(message);
        let mut out = vec![27u8];
        out.extend_from_slice(&self.signature);
        out.extend_from_slice(&[0x90, 0x00]);
        out
    }
}

impl Transport for FakeLedger {
    fn exchange(&mut self, apdu: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let data = &apdu[5..5 + apdu[4] as usize];
        let response = match apdu[1] {
            INS_GET_ADDRESS => Self::address_response(),
            INS_SIGN_PERSONAL_MESSAGE => self.sign(apdu[2], data),
            _ => vec![0x6d, 0x00],
        };
        Ok(Zeroizing::new(response))
    }
}
