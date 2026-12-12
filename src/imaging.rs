use std::path::Path;

use image::{RgbImage, codecs::jpeg::JpegEncoder};

use crate::capture::{CaptureError, FrameSource};
use crate::config::{CameraConfig, ImageFormat, OutputConfig};

/// Lamp on, warm-up frames dropped, N frames averaged to cut sensor noise, lamp off.
pub fn capture_still(
    src: &mut dyn FrameSource,
    cfg: &CameraConfig,
) -> Result<RgbImage, CaptureError> {
    src.lamp(true);
    let r = frames_averaged(src, cfg);
    src.lamp(false);
    if r.is_ok() {
        src.done();
    }
    r
}

fn frames_averaged(
    src: &mut dyn FrameSource,
    cfg: &CameraConfig,
) -> Result<RgbImage, CaptureError> {
    let started = std::time::Instant::now();
    tracing::debug!(source = %src.describe(), warmup = cfg.warmup_frames, average = cfg.average_frames, "capture started");
    for i in 0..cfg.warmup_frames {
        let t = std::time::Instant::now();
        src.frame()
            .inspect_err(|e| tracing::warn!(frame = i, phase = "warmup", "frame failed: {e:?}"))?;
        tracing::trace!(
            frame = i,
            ms = t.elapsed().as_millis() as u64,
            "warm-up frame"
        );
    }
    let mut frames = Vec::with_capacity(cfg.average_frames as usize);
    for i in 0..cfg.average_frames.max(1) {
        let t = std::time::Instant::now();
        let f = src
            .frame()
            .inspect_err(|e| tracing::warn!(frame = i, phase = "average", "frame failed: {e:?}"))?;
        tracing::trace!(
            frame = i,
            ms = t.elapsed().as_millis() as u64,
            w = f.width(),
            h = f.height(),
            "frame"
        );
        frames.push(f);
    }
    tracing::debug!(ms = started.elapsed().as_millis() as u64, "capture done");
    Ok(average(&frames).unwrap_or_else(|| frames.swap_remove(0)))
}

/// None when frames are empty or differ in size.
pub fn average(frames: &[RgbImage]) -> Option<RgbImage> {
    let first = frames.first()?;
    let (w, h) = first.dimensions();
    if frames.iter().any(|f| f.dimensions() != (w, h)) {
        return None;
    }
    let mut sum = vec![0u32; (w * h * 3) as usize];
    for f in frames {
        for (s, p) in sum.iter_mut().zip(f.as_raw()) {
            *s += u32::from(*p);
        }
    }
    let n = frames.len() as u32;
    let data = sum.into_iter().map(|s| ((s + n / 2) / n) as u8).collect();
    RgbImage::from_raw(w, h, data)
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Stats {
    pub mean: f64,
    pub median: u8,
    pub clipped_pct: f64,
}

pub fn stats(img: &RgbImage) -> Stats {
    let mut hist = [0u64; 256];
    let mut total = 0u64;
    for p in img.pixels() {
        let l = luma(p.0);
        hist[l as usize] += 1;
        total += u64::from(l);
    }
    let n = u64::from(img.width()) * u64::from(img.height());
    if n == 0 {
        return Stats {
            mean: 0.0,
            median: 0,
            clipped_pct: 0.0,
        };
    }
    let mut acc = 0;
    let median = hist
        .iter()
        .position(|c| {
            acc += c;
            acc * 2 >= n
        })
        .unwrap_or(0) as u8;
    Stats {
        mean: total as f64 / n as f64,
        median,
        clipped_pct: hist[255] as f64 * 100.0 / n as f64,
    }
}

pub fn luma([r, g, b]: [u8; 3]) -> u8 {
    ((u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000) as u8
}

/// The image as the configured file format, ready to write or upload.
pub fn encode(img: &RgbImage, out: &OutputConfig) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    match out.format {
        ImageFormat::Jpeg => {
            JpegEncoder::new_with_quality(&mut bytes, out.jpeg_quality).encode_image(img)?
        }
        ImageFormat::Png => img.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )?,
    }
    Ok(bytes)
}

pub fn save(img: &RgbImage, path: &Path, out: &OutputConfig) -> anyhow::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, encode(img, out)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn average_rounds_per_channel() {
        let a = RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 255]));
        let b = RgbImage::from_pixel(2, 2, image::Rgb([11, 30, 255]));
        let avg = average(&[a, b]).map(|i| i.get_pixel(0, 0).0);
        assert_eq!(avg, Some([11, 25, 255]));
    }

    #[test]
    fn average_rejects_mixed_sizes() {
        let a = RgbImage::new(2, 2);
        let b = RgbImage::new(3, 2);
        assert!(average(&[a, b]).is_none());
    }

    #[test]
    fn stats_counts_clipping() {
        let mut img = RgbImage::from_pixel(10, 10, image::Rgb([230, 230, 230]));
        img.put_pixel(0, 0, image::Rgb([255, 255, 255]));
        let s = stats(&img);
        assert_eq!(s.median, 230);
        assert!((s.clipped_pct - 1.0).abs() < 1e-9);
    }
}
