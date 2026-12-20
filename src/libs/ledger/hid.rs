//! USB-HID transport, on the computer only.

use anyhow::{anyhow, Result};
use hidapi::{HidApi, HidDevice};
use zeroize::Zeroizing;

use super::frame::{packets, Reassembler, PACKET_LEN};
use super::Transport;

const LEDGER_VENDOR_ID: u16 = 0x2c97;
const LEDGER_USAGE_PAGE: u16 = 0xffa0;

/// The first read waits for the owner to confirm on the device.
const CONFIRMATION_TIMEOUT_MS: i32 = 120_000;
const PACKET_TIMEOUT_MS: i32 = 5_000;

pub struct HidTransport {
    device: HidDevice,
}

impl HidTransport {
    pub fn open() -> Result<Self> {
        let api = HidApi::new().map_err(|_| anyhow!("Could not access the USB"))?;
        let info = api
            .device_list()
            .find(|device| {
                device.vendor_id() == LEDGER_VENDOR_ID
                    && (device.usage_page() == LEDGER_USAGE_PAGE || device.interface_number() == 0)
            })
            .ok_or_else(|| {
                anyhow!("Ledger not found: connect it, unlock it and open the Ethereum app")
            })?;
        let device = info
            .open_device(&api)
            .map_err(|_| anyhow!("Could not open the Ledger"))?;
        Ok(Self { device })
    }
}

impl Transport for HidTransport {
    fn exchange(&mut self, apdu: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        for packet in packets(apdu)? {
            // Byte 0 is the report id, always zero on the Ledger.
            let mut report = [0u8; PACKET_LEN + 1];
            report[1..].copy_from_slice(&packet);
            self.device
                .write(&report)
                .map_err(|_| anyhow!("Failed to send data to the Ledger"))?;
        }

        let mut reassembler = Reassembler::default();
        let mut timeout = CONFIRMATION_TIMEOUT_MS;
        loop {
            let mut buffer = Zeroizing::new([0u8; PACKET_LEN]);
            let read = self
                .device
                .read_timeout(buffer.as_mut(), timeout)
                .map_err(|_| anyhow!("Failed to read the response from the Ledger"))?;
            if read == 0 {
                return Err(anyhow!("The Ledger did not respond (timed out)"));
            }
            if let Some(response) = reassembler.push(&buffer[..read]) {
                return Ok(response);
            }
            // Only after the response starts does the deadline shorten: an old
            // ignored packet must not cut short the wait for the confirmation.
            if reassembler.started() {
                timeout = PACKET_TIMEOUT_MS;
            }
        }
    }
}
