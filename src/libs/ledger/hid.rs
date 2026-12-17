//! Transporte USB-HID, só no computador.

use anyhow::{anyhow, Result};
use hidapi::{HidApi, HidDevice};
use zeroize::Zeroizing;

use super::frame::{packets, Reassembler, PACKET_LEN};
use super::Transport;

const LEDGER_VENDOR_ID: u16 = 0x2c97;
const LEDGER_USAGE_PAGE: u16 = 0xffa0;

/// A primeira leitura espera o dono confirmar no aparelho.
const CONFIRMATION_TIMEOUT_MS: i32 = 120_000;
const PACKET_TIMEOUT_MS: i32 = 5_000;

pub struct HidTransport {
    device: HidDevice,
}

impl HidTransport {
    pub fn open() -> Result<Self> {
        let api = HidApi::new().map_err(|_| anyhow!("Não foi possível acessar o USB"))?;
        let info = api
            .device_list()
            .find(|device| {
                device.vendor_id() == LEDGER_VENDOR_ID
                    && (device.usage_page() == LEDGER_USAGE_PAGE || device.interface_number() == 0)
            })
            .ok_or_else(|| {
                anyhow!("Ledger não encontrado: conecte, desbloqueie e abra o app Ethereum")
            })?;
        let device = info
            .open_device(&api)
            .map_err(|_| anyhow!("Não foi possível abrir o Ledger"))?;
        Ok(Self { device })
    }
}

impl Transport for HidTransport {
    fn exchange(&mut self, apdu: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        for packet in packets(apdu)? {
            // O byte 0 é o report id, sempre zero no Ledger.
            let mut report = [0u8; PACKET_LEN + 1];
            report[1..].copy_from_slice(&packet);
            self.device
                .write(&report)
                .map_err(|_| anyhow!("Falha ao enviar dados ao Ledger"))?;
        }

        let mut reassembler = Reassembler::default();
        let mut timeout = CONFIRMATION_TIMEOUT_MS;
        loop {
            let mut buffer = Zeroizing::new([0u8; PACKET_LEN]);
            let read = self
                .device
                .read_timeout(buffer.as_mut(), timeout)
                .map_err(|_| anyhow!("Falha ao ler a resposta do Ledger"))?;
            if read == 0 {
                return Err(anyhow!("O Ledger não respondeu (tempo esgotado)"));
            }
            if let Some(response) = reassembler.push(&buffer[..read]) {
                return Ok(response);
            }
            // Só depois de a resposta começar o prazo encurta: um pacote
            // velho ignorado não pode cortar a espera pela confirmação.
            if reassembler.started() {
                timeout = PACKET_TIMEOUT_MS;
            }
        }
    }
}
