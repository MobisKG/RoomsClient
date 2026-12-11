//! Hardware RoomsClient knows how to drive. A new kind of device starts here: an entry, then a driver.

/// What the device is for; the server and the cabinet act on the kind, not on the model.
#[allow(dead_code)] // key encoders and cameras get their drivers next; the kinds are agreed with the server now.
pub mod kind {
    pub const DOCUMENT_SCANNER: &str = "document_scanner";
    pub const KEY_ENCODER: &str = "key_encoder";
    pub const CAMERA: &str = "camera";
}

/// Where the vendor's driver for one OS is downloaded.
#[derive(Debug)]
pub struct Download {
    pub os: &'static str,
    pub url: &'static str,
}

#[derive(Debug)]
pub struct Model {
    /// Stable id of the model, sent to the server.
    pub id: &'static str,
    pub kind: &'static str,
    pub name: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub downloads: &'static [Download],
}

impl Model {
    /// The download for this computer's OS, if the vendor ships one.
    pub fn download(&self) -> Option<&'static str> {
        self.downloads
            .iter()
            .find(|d| d.os == std::env::consts::OS)
            .map(|d| d.url)
    }
}

pub const PLUSTEK_X50: Model = Model {
    id: "plustek-x50",
    kind: kind::DOCUMENT_SCANNER,
    name: "Plustek SecureScan X50",
    vid: 0x07b3,
    pid: 0x1505,
    // A UVC camera to the OS: Windows, macOS and Linux drive it out of the box, so no download.
    downloads: &[],
};

/// Replays frames from a folder (`--fake-camera`): lets the whole chain run without hardware.
pub const FAKE_SCANNER: Model = Model {
    id: "fake-scanner",
    kind: kind::DOCUMENT_SCANNER,
    name: "Test scanner (frames from a folder)",
    vid: 0,
    pid: 0,
    downloads: &[],
};

pub const MODELS: &[Model] = &[PLUSTEK_X50];

pub fn by_id(id: &str) -> Option<&'static Model> {
    MODELS
        .iter()
        .chain(std::iter::once(&FAKE_SCANNER))
        .find(|m| m.id == id)
}

pub fn by_usb(vid: u16, pid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.vid == vid && m.pid == pid)
}
