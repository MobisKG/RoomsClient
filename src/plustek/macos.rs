//! The extension unit by plain USB control requests: macOS lets them through beside its own camera driver.

use std::time::Duration;

use nusb::MaybeFuture;
use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient};

const SET_CUR: u8 = 0x01;
const GET_CUR: u8 = 0x81;
const CAMERA_TERMINAL: u16 = 0x0100;
const EXTENSION_UNIT: u16 = 0x0400;
const IRIS_ABSOLUTE: u8 = 0x09;
const TIMEOUT: Duration = Duration::from_millis(1000);
pub const WRITE_LEN: usize = 3;

pub struct Bus(nusb::Device);

impl Bus {
    /// `id` is AVFoundation's unique id: hex of the USB location, vendor and product.
    pub fn open(id: &str) -> anyhow::Result<Self> {
        let n = u64::from_str_radix(id.trim_start_matches("0x"), 16)
            .map_err(|_| anyhow::anyhow!("unexpected camera id {id}"))?;
        let location = (n >> 32) as u32;
        let info = nusb::list_devices()
            .wait()?
            .find(|d| d.location_id() == location)
            .ok_or_else(|| anyhow::anyhow!("no USB device at {location:#010x}"))?;
        Ok(Self(info.open().wait()?))
    }

    fn set_on(&self, entity: u16, sel: u8, data: &[u8]) -> anyhow::Result<()> {
        let request = ControlOut {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: SET_CUR,
            value: u16::from(sel) << 8,
            index: entity,
            data,
        };
        Ok(self.0.control_out(request, TIMEOUT).wait()?)
    }

    pub fn set(&self, sel: u8, bytes: &[u8]) -> anyhow::Result<()> {
        self.set_on(EXTENSION_UNIT, sel, bytes)
    }

    pub fn get(&self, sel: u8) -> anyhow::Result<u8> {
        let request = ControlIn {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: GET_CUR,
            value: u16::from(sel) << 8,
            index: EXTENSION_UNIT,
            length: 1,
        };
        let v = self.0.control_in(request, TIMEOUT).wait()?;
        v.first()
            .copied()
            .ok_or_else(|| anyhow::anyhow!("empty answer from the scanner"))
    }

    /// AVFoundation has no iris control; the device counts in tens of the Windows value.
    pub fn set_iris(&self, value: i64) -> anyhow::Result<()> {
        let steps = u16::try_from(value / 10)?;
        self.set_on(CAMERA_TERMINAL, IRIS_ABSOLUTE, &steps.to_le_bytes())
    }
}
