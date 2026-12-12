//! Reads a Plustek X50's controls and registers over USB and changes nothing in them.
//! macOS only: Windows' camera driver does not let plain USB requests through.

#[cfg(target_os = "macos")]
mod probe {
    use std::time::Duration;

    use nusb::MaybeFuture;
    use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient, TransferError};

    const TIMEOUT: Duration = Duration::from_millis(1000);
    const EXTENSION_UNIT: u16 = 0x0400;

    fn get(dev: &nusb::Device, entity: u16, sel: u8, len: u16) -> Result<Vec<u8>, TransferError> {
        let request = ControlIn {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: 0x81,
            value: u16::from(sel) << 8,
            index: entity,
            length: len,
        };
        dev.control_in(request, TIMEOUT).wait()
    }

    fn set(dev: &nusb::Device, sel: u8, data: &[u8]) -> Result<(), TransferError> {
        let request = ControlOut {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request: 0x01,
            value: u16::from(sel) << 8,
            index: EXTENSION_UNIT,
            data,
        };
        dev.control_out(request, TIMEOUT).wait()
    }

    fn register(dev: &nusb::Device, addr: u16) -> Result<Vec<u8>, TransferError> {
        for mode in [3u8, 1, 2] {
            set(dev, 1, &[mode])?;
        }
        set(dev, 2, &addr.to_le_bytes())?;
        let value = get(dev, EXTENSION_UNIT, 2, 1)?;
        set(dev, 1, &[1])?;
        Ok(value)
    }

    pub fn main() {
        let found = nusb::list_devices()
            .wait()
            .expect("cannot list USB devices")
            .find(|d| d.vendor_id() == 0x07b3 && d.product_id() == 0x1505);
        let Some(info) = found else {
            println!("no Plustek X50 on USB");
            return;
        };
        let dev = info.open().wait().expect("cannot open the scanner");
        println!("iris = {:02x?}", get(&dev, 0x0100, 0x09, 2));
        for (addr, name) in [(0x0180, "gpio"), (0x0183, "lamp"), (0x0184, "glass sensor")] {
            println!("{addr:#06x} {name} = {:02x?}", register(&dev, addr));
        }
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    probe::main();
    #[cfg(not(target_os = "macos"))]
    println!("this probe works on macOS only");
}
