//! RoomsClient as a gateway: the devices it can drive, the ones this desk paired, and how each is doing.
//!
//! Discovery is by USB ids against the catalog; a driver per model then says whether the OS can talk to it.
//! Paired devices are remembered on disk, so one unplugged shows as disconnected rather than vanishing.
pub mod catalog;
mod registry;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;

pub use catalog::Model;
pub use registry::Remembered;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Connected,
    Disconnected,
    /// Plugged in, but the OS has no driver for it: the window offers the vendor's download.
    NeedsDriver,
    Error,
}

/// A device seen on this computer right now.
#[derive(Debug, Clone)]
pub struct Seen {
    pub model: &'static Model,
    pub key: String,
    pub driver_ok: bool,
}

/// One row of the window and of the report to the server.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceView {
    pub uid: String,
    pub kind: &'static str,
    pub model: &'static str,
    pub name: String,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip)]
    pub paired: bool,
    #[serde(skip)]
    pub download: Option<&'static str>,
    #[serde(skip)]
    pub key: String,
}

#[derive(Default)]
struct State {
    remembered: Vec<Remembered>,
    seen: Vec<Seen>,
    /// Errors reported by drivers at work (a scan that failed), by uid, with when they happened.
    errors: HashMap<String, (String, std::time::Instant)>,
    version: u64,
}

const ERROR_HOLDS: Duration = Duration::from_secs(5 * 60);

static STATE: Mutex<Option<State>> = Mutex::new(None);
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);
static FAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(State::default))
}

/// Loads the paired devices and starts watching the hardware.
pub fn start(file: PathBuf, fake_camera: bool) {
    FAKE.store(fake_camera, std::sync::atomic::Ordering::Relaxed);
    let (remembered, fresh) = registry::load(&file);
    *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(file);
    with(|s| s.remembered = remembered);
    refresh();
    // Installs from before the gateway had no list: the scanner they used keeps working without a click.
    if fresh {
        let scanners: Vec<Seen> = with(|s| {
            s.seen
                .iter()
                .filter(|d| d.model.kind == catalog::kind::DOCUMENT_SCANNER)
                .cloned()
                .collect()
        });
        for d in scanners {
            pair(d.model.id, &d.key);
        }
    }
    std::thread::Builder::new()
        .name("devices".into())
        .spawn(|| {
            loop {
                std::thread::sleep(Duration::from_secs(3));
                refresh();
            }
        })
        .ok();
}

fn refresh() {
    let mut seen = discover();
    if FAKE.load(std::sync::atomic::Ordering::Relaxed) {
        seen.push(Seen {
            model: &catalog::FAKE_SCANNER,
            key: "fake".into(),
            driver_ok: true,
        });
    }
    let changed = with(|s| {
        let before = keys(&s.seen);
        let after = keys(&seen);
        // An error is about one attempt: it goes once the device was replugged or after a while, so it never
        // locks the device out of the very scan that would show it works again.
        let errors = s.errors.len();
        let remembered = &s.remembered;
        s.errors.retain(|uid, (_, at)| {
            let present = remembered
                .iter()
                .find(|r| &r.uid == uid)
                .is_some_and(|r| seen.iter().any(|d| d.model.id == r.model && d.key == r.key));
            present && at.elapsed() < ERROR_HOLDS
        });
        let cleared = errors != s.errors.len();
        s.seen = seen;
        before != after || cleared
    });
    if changed {
        bump();
    }
}

fn keys(seen: &[Seen]) -> Vec<(String, String, bool)> {
    let mut k: Vec<_> = seen
        .iter()
        .map(|d| (d.model.id.to_string(), d.key.clone(), d.driver_ok))
        .collect();
    k.sort();
    k
}

fn bump() {
    with(|s| s.version += 1);
    crate::link::update(|_| {});
}

/// Changes whenever anything the server or the window should know about changed.
pub fn version() -> u64 {
    with(|s| s.version)
}

/// USB devices that match the catalog, with whether the OS has a driver bound to them.
fn discover() -> Vec<Seen> {
    use nusb::MaybeFuture;
    let Ok(list) = nusb::list_devices().wait() else {
        return Vec::new();
    };
    let matched: Vec<(nusb::DeviceInfo, &'static Model)> = list
        .filter_map(|info| catalog::by_usb(info.vendor_id(), info.product_id()).map(|m| (info, m)))
        .collect();
    // Listing cameras is not free on Windows: only when one of ours is plugged in.
    let cameras = if matched.is_empty() {
        None
    } else {
        camera_names()
    };
    matched
        .into_iter()
        .map(|(info, model)| {
            let key = info
                .serial_number()
                .filter(|s| !s.trim().is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("{:04x}:{:04x}", model.vid, model.pid));
            let driver_ok = driver_ok(model, &info, &cameras);
            Seen {
                model,
                key,
                driver_ok,
            }
        })
        .collect()
}

/// For a camera-class device: is it among the cameras the OS offers? Elsewhere: is any driver bound?
fn driver_ok(model: &Model, info: &nusb::DeviceInfo, cameras: &Option<Vec<String>>) -> bool {
    #[cfg(windows)]
    if info.driver().is_none() {
        return false;
    }
    let _ = info;
    if model.kind == catalog::kind::DOCUMENT_SCANNER {
        // Windows and Linux name the ids in hex, macOS in decimal.
        let (hex, dec) = (format!("{:04x}", model.pid), model.pid.to_string());
        return cameras
            .as_ref()
            // The camera list failed to come: not a reason to tell people to install anything.
            .is_none_or(|names| names.iter().any(|n| n.contains(&hex) || n.contains(&dec)));
    }
    true
}

/// Camera descriptions, lowercased, as the capture backend lists them (they carry VID/PID).
fn camera_names() -> Option<Vec<String>> {
    crate::capture::list_devices().ok().map(|list| {
        list.iter()
            .map(|c| format!("{} {} {}", c.human_name(), c.description(), c.misc()).to_lowercase())
            .collect()
    })
}

/// Every device the window should list: paired ones (seen or not) and unpaired ones plugged in.
pub fn list() -> Vec<DeviceView> {
    with(|s| {
        let mut out: Vec<DeviceView> = s
            .remembered
            .iter()
            .filter_map(|r| {
                let model = catalog::by_id(&r.model)?;
                let seen = s
                    .seen
                    .iter()
                    .find(|d| d.model.id == r.model && d.key == r.key);
                let error = s.errors.get(&r.uid).map(|(e, _)| e.clone());
                let status = match seen {
                    None => Status::Disconnected,
                    Some(d) if !d.driver_ok => Status::NeedsDriver,
                    Some(_) if error.is_some() => Status::Error,
                    Some(_) => Status::Connected,
                };
                Some(DeviceView {
                    uid: r.uid.clone(),
                    kind: model.kind,
                    model: model.id,
                    name: r.name.clone(),
                    status,
                    error,
                    paired: true,
                    download: model.download(),
                    key: r.key.clone(),
                })
            })
            .collect();
        for d in &s.seen {
            if s.remembered
                .iter()
                .any(|r| r.model == d.model.id && r.key == d.key)
            {
                continue;
            }
            out.push(DeviceView {
                uid: String::new(),
                kind: d.model.kind,
                model: d.model.id,
                name: d.model.name.to_string(),
                status: if d.driver_ok {
                    Status::Connected
                } else {
                    Status::NeedsDriver
                },
                error: None,
                paired: false,
                download: d.model.download(),
                key: d.key.clone(),
            });
        }
        out
    })
}

/// What the server keeps: the paired devices only.
pub fn report() -> Vec<DeviceView> {
    list().into_iter().filter(|d| d.paired).collect()
}

/// Remembers a device plugged in now; from then on it is listed even when unplugged.
pub fn pair(model: &str, key: &str) {
    let Some(m) = catalog::by_id(model) else {
        return;
    };
    let saved = with(|s| {
        if s.remembered
            .iter()
            .any(|r| r.model == model && r.key == key)
        {
            return None;
        }
        s.remembered.push(Remembered::new(m, key));
        Some(s.remembered.clone())
    });
    if let Some(list) = saved {
        save(&list);
        bump();
    }
}

pub fn forget(uid: &str) {
    let list = with(|s| {
        s.remembered.retain(|r| r.uid != uid);
        s.errors.remove(uid);
        s.remembered.clone()
    });
    save(&list);
    bump();
}

fn save(list: &[Remembered]) {
    if let Some(file) = FILE.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && let Err(e) = registry::save(file, list)
    {
        tracing::error!("cannot save paired devices: {e:#}");
    }
}

/// A driver at work reports how it went: an error shows on the device until the next success.
pub fn set_error(uid: &str, error: Option<String>) {
    let changed = with(|s| match error {
        Some(e) => {
            s.errors
                .insert(uid.to_string(), (e.clone(), std::time::Instant::now()))
                .map(|(old, _)| old)
                .as_deref()
                != Some(e.as_str())
        }
        None => s.errors.remove(uid).is_some(),
    });
    if changed {
        bump();
    }
}

/// The paired device a command is for: by uid when the server names one, else the only one of the kind.
pub fn ready(kind: &str, uid: Option<&str>) -> Result<DeviceView, &'static str> {
    let mut of_kind = report().into_iter().filter(|d| d.kind == kind);
    let device = match uid {
        Some(uid) => of_kind.find(|d| d.uid == uid),
        None => of_kind.next(),
    }
    .ok_or("device_not_paired")?;
    match device.status {
        Status::Disconnected => Err("device_disconnected"),
        Status::NeedsDriver => Err("driver_missing"),
        _ => Ok(device),
    }
}
