//! The extension unit through Media Foundation: Windows' camera driver owns the device.

use windows::Win32::Media::KernelStreaming::{
    IKsControl, IKsTopologyInfo, KSIDENTIFIER, KSNODETYPE_DEV_SPECIFIC, KSP_NODE,
    KSPROPERTY_TYPE_GET, KSPROPERTY_TYPE_SET, KSPROPERTY_TYPE_TOPOLOGY,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, HSTRING, Interface};

const XU_SET: GUID = GUID::from_u128(0x5a215226_3289_4156_894a_5c557cdf9664);
/// The driver wants its full length for a register write, not the three bytes that go over the wire.
pub const WRITE_LEN: usize = 4;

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
}

/// The device opened only for its registers; this works while another handle streams.
pub struct Bus {
    source: IMFMediaSource,
    xu: Xu,
}
// SAFETY: the objects live in the multithreaded apartment and every register sequence is serialised by the caller.
unsafe impl Send for Bus {}

impl Bus {
    /// `id` is the camera's symbolic link.
    pub fn open(id: &str) -> anyhow::Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let opened = (|| {
                let mut attrs: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attrs, 2)?;
                let attrs = attrs.ok_or_else(|| anyhow::anyhow!("no attribute store"))?;
                attrs.SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                )?;
                attrs.SetString(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                    &HSTRING::from(id),
                )?;
                let source = MFCreateDeviceSource(&attrs)?;
                match Xu::open(&source) {
                    Ok(xu) => Ok(Self { source, xu }),
                    Err(e) => {
                        let _ = source.Shutdown();
                        Err(e)
                    }
                }
            })();
            if opened.is_err() {
                let _ = MFShutdown();
            }
            opened
        }
    }

    pub fn set(&self, sel: u8, bytes: &[u8]) -> anyhow::Result<()> {
        let mut b = bytes.to_vec();
        unsafe { self.xu.call(sel.into(), KSPROPERTY_TYPE_SET, &mut b) }.map(|_| ())
    }

    pub fn get(&self, sel: u8) -> anyhow::Result<u8> {
        let mut v = [0u8; 1];
        unsafe { self.xu.call(sel.into(), KSPROPERTY_TYPE_GET, &mut v) }?;
        Ok(v[0])
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        unsafe {
            let _ = self.source.Shutdown();
            let _ = MFShutdown();
        }
    }
}
