//! Plustek X-series passport scanners (eMPIA bridge): the white lamp is a GPIO bit behind the camera's
//! vendor extension unit, and nothing in UVC turns it on. Register map from Plustek's Camera.dll (LampWhite).

use std::time::Duration;

use windows::Win32::Media::KernelStreaming::{
    IKsControl, IKsTopologyInfo, KSIDENTIFIER, KSNODETYPE_DEV_SPECIFIC, KSP_NODE,
    KSPROPERTY_TYPE_GET, KSPROPERTY_TYPE_SET, KSPROPERTY_TYPE_TOPOLOGY,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, HSTRING, Interface};

const XU_SET: GUID = GUID::from_u128(0x5a215226_3289_4156_894a_5c557cdf9664);
const LAMP_REG: u16 = 0x0183;
const LAMP_WHITE: u8 = 0x02;
const LAMP_OTHER: u8 = 0x04;
const GPIO_REG: u16 = 0x0180;
const GPIO_OTHER_LAMP: u8 = 0x40;
/// Plustek's own pause after the lamp comes on (Camera.ini, DelayTime-2M-LampOn).
pub const LAMP_SETTLE: Duration = Duration::from_millis(2000);

struct Xu {
    ks: IKsControl,
    node: u32,
}

impl Xu {
    unsafe fn open(source: &IMFMediaSource) -> anyhow::Result<Self> {
        unsafe {
            let topo: IKsTopologyInfo = source.cast()?;
            let n = topo.NumNodes()?;
            let node = (0..n)
                .rev()
                .find(|&i| {
                    topo.get_NodeType(i)
                        .is_ok_and(|t| t == KSNODETYPE_DEV_SPECIFIC)
                })
                .ok_or_else(|| anyhow::anyhow!("no vendor extension unit among {n} nodes"))?;
            Ok(Self {
                ks: source.cast()?,
                node,
            })
        }
    }

    unsafe fn call(&self, sel: u32, flags: u32, data: &mut [u8]) -> anyhow::Result<u32> {
        unsafe {
            let mut p = KSP_NODE {
                Property: KSIDENTIFIER::default(),
                NodeId: self.node,
                Reserved: 0,
            };
            p.Property.Anonymous.Anonymous.Set = XU_SET;
            p.Property.Anonymous.Anonymous.Id = sel;
            p.Property.Anonymous.Anonymous.Flags = flags | KSPROPERTY_TYPE_TOPOLOGY;
            let mut got = 0u32;
            self.ks.KsProperty(
                &p.Property,
                std::mem::size_of::<KSP_NODE>() as u32,
                data.as_mut_ptr().cast(),
                data.len() as u32,
                &mut got,
            )?;
            Ok(got)
        }
    }

    unsafe fn set(&self, sel: u32, bytes: &[u8]) -> anyhow::Result<()> {
        let mut b = bytes.to_vec();
        unsafe { self.call(sel, KSPROPERTY_TYPE_SET, &mut b) }.map(|_| ())
    }

    /// The sequence Plustek uses: modes 3, 1, 2, then the address on selector 2, which then reads the value.
    unsafe fn read(&self, addr: u16) -> anyhow::Result<u8> {
        unsafe {
            for mode in [3u8, 1, 2] {
                self.set(1, &[mode])?;
            }
            self.set(2, &addr.to_le_bytes())?;
            let mut v = [0u8; 1];
            self.call(2, KSPROPERTY_TYPE_GET, &mut v)?;
            self.set(1, &[1])?;
            Ok(v[0])
        }
    }

    /// Mode 4, then address and value on selector 3; the driver wants its full 4-byte length.
    unsafe fn write(&self, addr: u16, value: u8) -> anyhow::Result<()> {
        unsafe {
            self.set(1, &[4])?;
            let [lo, hi] = addr.to_le_bytes();
            self.set(3, &[lo, hi, value, 0])?;
            self.set(1, &[1])
        }
    }

    unsafe fn update(&self, addr: u16, f: impl Fn(u8) -> u8) -> anyhow::Result<()> {
        unsafe {
            let before = self.read(addr)?;
            let after = f(before);
            if after != before {
                self.write(addr, after)?;
            }
            tracing::debug!(
                addr = format!("{addr:04x}"),
                before = format!("{before:02x}"),
                after = format!("{after:02x}"),
                "scanner register"
            );
            Ok(())
        }
    }
}

/// Opens the device only for its registers; this works while another handle streams.
fn with_xu<T>(symlink: &str, f: impl FnOnce(&Xu) -> anyhow::Result<T>) -> anyhow::Result<T> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let r = (|| {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.ok_or_else(|| anyhow::anyhow!("no attribute store"))?;
            attrs.SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )?;
            attrs.SetString(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                &HSTRING::from(symlink),
            )?;
            let source = MFCreateDeviceSource(&attrs)?;
            let r = Xu::open(&source).and_then(|xu| f(&xu));
            let _ = source.Shutdown();
            r
        })();
        let _ = MFShutdown();
        r
    }
}

/// White lamp on (IR/UV off, as Plustek's LampWhite does) or off.
pub fn lamp(symlink: &str, on: bool) -> anyhow::Result<()> {
    with_xu(symlink, |xu| unsafe {
        if on {
            xu.update(GPIO_REG, |v| v & !GPIO_OTHER_LAMP)?;
            xu.update(LAMP_REG, |v| (v | LAMP_WHITE) & !LAMP_OTHER)
        } else {
            xu.update(LAMP_REG, |v| v & !LAMP_WHITE)
        }
    })
}
