//! Ledger's HID framing: an APDU travels in 64-byte packets.
//!
//! Each packet starts with a channel (2 bytes), the `0x05` mark and the
//! sequence number (2 bytes). The first one also carries the APDU's total size in 2
//! bytes; whatever is left of the last packet is filled with zeros.

use anyhow::{anyhow, Result};
use zeroize::{Zeroize, Zeroizing};

pub const PACKET_LEN: usize = 64;

const CHANNEL: u16 = 0x0101;
const TAG: u8 = 0x05;
const HEADER_LEN: usize = 5;

/// Slices an APDU into HID packets.
pub fn packets(apdu: &[u8]) -> Result<Vec<[u8; PACKET_LEN]>> {
    let total = u16::try_from(apdu.len()).map_err(|_| anyhow!("APDU too long"))?;
    let mut data = Zeroizing::new(Vec::with_capacity(2 + apdu.len()));
    data.extend_from_slice(&total.to_be_bytes());
    data.extend_from_slice(apdu);

    let mut out = Vec::new();
    for (sequence, chunk) in data.chunks(PACKET_LEN - HEADER_LEN).enumerate() {
        let sequence = u16::try_from(sequence).map_err(|_| anyhow!("APDU too long"))?;
        let mut packet = [0u8; PACKET_LEN];
        packet[0..2].copy_from_slice(&CHANNEL.to_be_bytes());
        packet[2] = TAG;
        packet[3..5].copy_from_slice(&sequence.to_be_bytes());
        packet[HEADER_LEN..HEADER_LEN + chunk.len()].copy_from_slice(chunk);
        out.push(packet);
    }
    Ok(out)
}

/// Reassembles the response from the packets that arrive.
#[derive(Default)]
pub struct Reassembler {
    total: Option<usize>,
    sequence: u16,
    data: Vec<u8>,
}

impl Reassembler {
    /// Has the first packet of the response arrived yet?
    pub fn started(&self) -> bool {
        self.sequence > 0
    }

    /// Receives a packet; returns the response when it becomes complete.
    ///
    /// A packet from another channel or out of sequence is ignored, as the
    /// official library does: it may be left over from a previous conversation.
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
