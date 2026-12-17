//! Enquadramento HID da Ledger: um APDU viaja em pacotes de 64 bytes.
//!
//! Cada pacote começa com canal (2 bytes), a marca `0x05` e o número de
//! sequência (2 bytes). O primeiro traz ainda o tamanho total do APDU em 2
//! bytes; o que sobra do último pacote é preenchido com zeros.

use anyhow::{anyhow, Result};
use zeroize::{Zeroize, Zeroizing};

pub const PACKET_LEN: usize = 64;

const CHANNEL: u16 = 0x0101;
const TAG: u8 = 0x05;
const HEADER_LEN: usize = 5;

/// Fatia um APDU em pacotes HID.
pub fn packets(apdu: &[u8]) -> Result<Vec<[u8; PACKET_LEN]>> {
    let total = u16::try_from(apdu.len()).map_err(|_| anyhow!("APDU longo demais"))?;
    let mut data = Zeroizing::new(Vec::with_capacity(2 + apdu.len()));
    data.extend_from_slice(&total.to_be_bytes());
    data.extend_from_slice(apdu);

    let mut out = Vec::new();
    for (sequence, chunk) in data.chunks(PACKET_LEN - HEADER_LEN).enumerate() {
        let sequence = u16::try_from(sequence).map_err(|_| anyhow!("APDU longo demais"))?;
        let mut packet = [0u8; PACKET_LEN];
        packet[0..2].copy_from_slice(&CHANNEL.to_be_bytes());
        packet[2] = TAG;
        packet[3..5].copy_from_slice(&sequence.to_be_bytes());
        packet[HEADER_LEN..HEADER_LEN + chunk.len()].copy_from_slice(chunk);
        out.push(packet);
    }
    Ok(out)
}

/// Remonta a resposta a partir dos pacotes que chegam.
#[derive(Default)]
pub struct Reassembler {
    total: Option<usize>,
    sequence: u16,
    data: Vec<u8>,
}

impl Reassembler {
    /// Já chegou o primeiro pacote da resposta?
    pub fn started(&self) -> bool {
        self.sequence > 0
    }

    /// Recebe um pacote; devolve a resposta quando ela fica completa.
    ///
    /// Pacote de outro canal ou fora de sequência é ignorado, como faz a
    /// biblioteca oficial: pode ser resto de uma conversa anterior.
    pub fn push(&mut self, packet: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        if packet.len() < HEADER_LEN
            || u16::from_be_bytes([packet[0], packet[1]]) != CHANNEL
            || packet[2] != TAG
            || u16::from_be_bytes([packet[3], packet[4]]) != self.sequence
        {
            return None;
        }

        let body = if self.sequence == 0 {
            if packet.len() < HEADER_LEN + 2 {
                return None;
            }
            self.total = Some(u16::from_be_bytes([packet[5], packet[6]]) as usize);
            &packet[HEADER_LEN + 2..]
        } else {
            &packet[HEADER_LEN..]
        };
        self.data.extend_from_slice(body);
        self.sequence = self.sequence.wrapping_add(1);

        let total = self.total?;
        if self.data.len() < total {
            return None;
        }
        self.data.truncate(total);
        Some(Zeroizing::new(std::mem::take(&mut self.data)))
    }
}

impl Drop for Reassembler {
    fn drop(&mut self) {
        self.data.zeroize();
    }
}
