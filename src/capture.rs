use std::path::{Path, PathBuf};

use image::RgbImage;
use nokhwa::Camera;
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{
    ApiBackend, CameraFormat, CameraIndex, CameraInfo, ControlValueSetter, KnownCameraControl,
    RequestedFormat, RequestedFormatType, Resolution,
};

use crate::config::{CameraConfig, parse_resolution};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("scanner not found (vid {vid}, pid {pid}, name {name:?})")]
    NotFound {
        vid: String,
        pid: String,
        name: String,
    },
    #[error("camera error: {0}")]
    Camera(#[from] nokhwa::NokhwaError),
    #[error("fake camera: {0}")]
    Fake(String),
}

/// Hidden behind a trait so the detector and imaging run on recorded frames without a device.
pub trait FrameSource {
    fn frame(&mut self) -> Result<RgbImage, CaptureError>;
    fn describe(&self) -> String;
}

pub fn backend() -> ApiBackend {
    nokhwa::native_api_backend().unwrap_or(ApiBackend::Auto)
}

/// macOS needs explicit camera permission before any query.
pub fn init() {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        nokhwa::nokhwa_initialize(move |granted| {
            let _ = tx.send(granted);
        });
        match rx.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(true) => {}
            _ => tracing::warn!("camera permission was not granted"),
        }
    }
}

pub fn list_devices() -> Result<Vec<CameraInfo>, CaptureError> {
    Ok(nokhwa::query(backend())?)
}

/// Matches by VID/PID in the device path (hex on Windows/Linux, decimal on macOS), then by name.
pub fn find_device(cfg: &CameraConfig) -> Result<CameraInfo, CaptureError> {
    let devices = list_devices()?;
    for d in &devices {
        tracing::debug!(index = %d.index(), name = %d.human_name(), description = %d.description(), misc = %d.misc(), "camera seen");
    }
    let vid = cfg.vid.to_ascii_lowercase();
    let pid = cfg.pid.to_ascii_lowercase();
    let dec = |h: &str| u32::from_str_radix(h, 16).ok().map(|v| v.to_string());
    let (vid_dec, pid_dec) = (dec(&vid), dec(&pid));

    let by_id = devices.iter().find(|d| {
        let hay =
            format!("{} {} {}", d.human_name(), d.description(), d.misc()).to_ascii_lowercase();
        let hex = hay.contains(&format!("vid_{vid}")) && hay.contains(&format!("pid_{pid}"))
            || hay.contains(&format!("{vid}:{pid}"));
        let decimal = match (&vid_dec, &pid_dec) {
            (Some(v), Some(p)) => {
                hay.contains(&format!("vendorid_{v}")) && hay.contains(&format!("productid_{p}"))
            }
            _ => false,
        };
        hex || decimal
    });
    let by_name = || {
        devices
            .iter()
            .find(|d| !cfg.match_name.is_empty() && d.human_name().contains(&cfg.match_name))
    };
    by_id
        .or_else(by_name)
        .cloned()
        .ok_or_else(|| CaptureError::NotFound {
            vid: cfg.vid.clone(),
            pid: cfg.pid.clone(),
            name: cfg.match_name.clone(),
        })
}

pub fn open_camera(index: CameraIndex, resolution: &str) -> Result<Camera, CaptureError> {
    let requested = match parse_resolution(resolution).ok().flatten() {
        Some((w, h)) => RequestedFormatType::HighestResolution(Resolution::new(w, h)),
        None => RequestedFormatType::AbsoluteHighestResolution,
    };
    let mut cam = Camera::with_backend(
        index,
        RequestedFormat::new::<RgbFormat>(requested),
        backend(),
    )?;
    prefer_uncompressed(&mut cam);
    if let Ok(all) = cam.compatible_camera_formats() {
        let list: Vec<String> = all.iter().map(|f| f.to_string()).collect();
        tracing::debug!(formats = ?list, "formats the camera offers");
    }
    tracing::debug!(requested = resolution, chosen = %cam.camera_format(), "camera format");
    Ok(cam)
}

/// At the same max resolution, YUY2/NV12 beats MJPEG for quality.
/// Settles on a format the camera really lists, at the chosen size: uncompressed if it has one, at its fastest rate.
/// nokhwa may pick a frame rate the device does not offer (2048x1536@1 on a Plustek X50 that only does @4), and
/// Media Foundation then refuses to start the stream (0xC00D3704).
fn prefer_uncompressed(cam: &mut Camera) {
    let current = cam.camera_format();
    let Ok(formats) = cam.compatible_camera_formats() else {
        return;
    };
    let same_size = || {
        formats
            .iter()
            .filter(|f| f.resolution() == current.resolution())
    };
    let best = same_size()
        .filter(|f| f.format() != nokhwa::utils::FrameFormat::MJPEG)
        .max_by_key(|f| f.frame_rate())
        .or_else(|| same_size().max_by_key(|f| f.frame_rate()))
        .copied();
    let Some(fmt) = best else { return };
    if fmt == current {
        return;
    }
    if let Err(e) = cam.set_camera_requset(RequestedFormat::new::<RgbFormat>(
        RequestedFormatType::Exact(fmt),
    )) {
        tracing::warn!("cannot switch to {fmt}: {e}");
    }
}

pub fn sorted_formats(cam: &mut Camera) -> Vec<CameraFormat> {
    let mut formats = cam.compatible_camera_formats().unwrap_or_default();
    formats.sort_by_key(|f| {
        (
            std::cmp::Reverse(f.width() * f.height()),
            f.format(),
            std::cmp::Reverse(f.frame_rate()),
        )
    });
    formats.dedup();
    formats
}

pub struct DeviceSource {
    cam: std::mem::ManuallyDrop<Camera>,
    name: String,
}

impl DeviceSource {
    pub fn open(cfg: &CameraConfig) -> Result<Self, CaptureError> {
        let info = find_device(cfg)?;
        tracing::debug!(device = %info.human_name(), misc = %info.misc(), "opening camera");
        let mut cam = open_camera(info.index().clone(), &cfg.resolution)
            .inspect_err(|e| tracing::warn!("open failed: {e:?}"))?;
        if cfg.manual_exposure {
            apply_manual_controls(&mut cam, cfg);
        }
        cam.open_stream()
            .inspect_err(|e| tracing::warn!("stream start failed: {e:?}"))?;
        tracing::info!(device = %info.human_name(), format = %cam.camera_format(), "camera opened");
        Ok(Self {
            cam: std::mem::ManuallyDrop::new(cam),
            name: info.human_name(),
        })
    }
}

fn apply_manual_controls(cam: &mut Camera, cfg: &CameraConfig) {
    let wanted = [
        (KnownCameraControl::Exposure, cfg.exposure),
        (KnownCameraControl::Gain, cfg.gain),
        (KnownCameraControl::WhiteBalance, cfg.white_balance),
    ];
    for (control, value) in wanted {
        let Some(v) = value else { continue };
        if let Err(e) = cam.set_camera_control(control, ControlValueSetter::Integer(v)) {
            tracing::warn!("cannot set {control:?}={v}: {e}");
        }
    }
}

impl FrameSource for DeviceSource {
    fn frame(&mut self) -> Result<RgbImage, CaptureError> {
        let buf = self.cam.frame()?;
        let res = buf.resolution();
        let mut data = vec![0u8; (res.width() * res.height() * 3) as usize];
        buf.decode_image_to_buffer::<RgbFormat>(&mut data)?;
        RgbImage::from_raw(res.width(), res.height(), data)
            .ok_or_else(|| CaptureError::Fake("decoded buffer size mismatch".into()))
    }

    fn describe(&self) -> String {
        format!("{} ({})", self.name, self.cam.camera_format())
    }
}

impl Drop for DeviceSource {
    fn drop(&mut self) {
        let _ = self.cam.stop_stream();
        // SAFETY: taken once, the field is never touched after drop.
        release(unsafe { std::mem::ManuallyDrop::take(&mut self.cam) });
    }
}

/// nokhwa's Media Foundation backend crashes (access violation) when a Camera is dropped,
/// so on Windows the handle is leaked; the OS frees it on process exit.
pub fn release(cam: Camera) {
    if cfg!(windows) {
        std::mem::forget(cam);
    } else {
        drop(cam);
    }
}

/// Replays images from a folder (sorted by name), looping — for development without the scanner.
pub struct FakeSource {
    files: Vec<PathBuf>,
    pos: usize,
    dir: PathBuf,
}

impl FakeSource {
    pub fn open(dir: &Path) -> Result<Self, CaptureError> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| CaptureError::Fake(format!("{}: {e}", dir.display())))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                matches!(
                    p.extension()
                        .and_then(|e| e.to_str())
                        .map(str::to_ascii_lowercase)
                        .as_deref(),
                    Some("png" | "jpg" | "jpeg")
                )
            })
            .collect();
        files.sort();
        if files.is_empty() {
            return Err(CaptureError::Fake(format!(
                "no png/jpg frames in {}",
                dir.display()
            )));
        }
        Ok(Self {
            files,
            pos: 0,
            dir: dir.to_path_buf(),
        })
    }
}

impl FrameSource for FakeSource {
    fn frame(&mut self) -> Result<RgbImage, CaptureError> {
        let path = &self.files[self.pos % self.files.len()];
        self.pos += 1;
        image::open(path)
            .map(|i| i.to_rgb8())
            .map_err(|e| CaptureError::Fake(format!("{}: {e}", path.display())))
    }

    fn describe(&self) -> String {
        format!(
            "fake camera {} ({} frames)",
            self.dir.display(),
            self.files.len()
        )
    }
}
