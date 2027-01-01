//! Read-only metrics and labeled contact sheets shared by CLI and MCP.

use font8x8::{UnicodeFonts, BASIC_FONTS};
use image::{DynamicImage, GenericImageView, Rgb, RgbImage};
use lumo_core::{store::Root, Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::tools::open_version;

#[derive(Debug, Serialize)]
pub struct Analysis {
    pub width: u32,
    pub height: u32,
    pub histogram: [u64; 16],
    pub mean_luma: f64,
    pub ev_offset: f64,
    pub shadow_clip_pct: f64,
    pub highlight_clip_pct: f64,
    pub rgb_cast: [f64; 3],
    pub sharpness: f64,
}

/// Estimate on a bounded sample at a consistent scale. Composite transparency
/// over white, as for JPEG previews. Luma and channel differences use 0..255 units.
pub fn analyze(image: &DynamicImage) -> Analysis {
    let (width, height) = image.dimensions();
    let sample;
    let image = if width.max(height) > 1024 {
        sample = image.thumbnail(1024, 1024);
        &sample
    } else {
        image
    };
    let mut gray = image::GrayImage::new(image.width(), image.height());
    let mut histogram = [0; 16];
    let mut channels = [0_u64; 3];
    let (mut shadows, mut highlights, mut sum) = (0_u64, 0_u64, 0_u64);
    for (x, y, p) in image.pixels() {
        let a = u32::from(p[3]);
        let [r, g, b] =
            [p[0], p[1], p[2]].map(|c| (u32::from(c) * a + 255 * (255 - a) + 127) / 255);
        for (total, value) in channels.iter_mut().zip([r, g, b]) {
            *total += u64::from(value);
        }
        let luma = ((2126 * r + 7152 * g + 722 * b + 5000) / 10000) as u8;
        gray[(x, y)] = image::Luma([luma]);
        histogram[usize::from(luma / 16)] += 1;
        shadows += u64::from(luma <= 2);
        highlights += u64::from(luma >= 253);
        sum += u64::from(luma);
    }
    let count = gray.as_raw().len().max(1) as f64;
    let mean_luma = sum as f64 / count;
    let neutral = channels.iter().sum::<u64>() as f64 / (3.0 * count);
    // Approximate correction in stops toward 18% gray (118 sRGB), bounded for black frames.
    let linear = ((mean_luma / 255.0 + 0.055) / 1.055).powf(2.4);
    Analysis {
        width,
        height,
        histogram,
        mean_luma,
        ev_offset: (0.18 / linear).log2().clamp(-5.0, 5.0),
        shadow_clip_pct: 100.0 * shadows as f64 / count,
        highlight_clip_pct: 100.0 * highlights as f64 / count,
        rgb_cast: channels.map(|sum| sum as f64 / count - neutral),
        sharpness: laplacian_variance(&gray),
    }
}

fn laplacian_variance(gray: &image::GrayImage) -> f64 {
    let (w, h) = gray.dimensions();
    if w < 3 || h < 3 {
        return 0.0;
    }
    let p = |x, y| i64::from(gray[(x, y)][0]);
    let (mut sum, mut squares) = (0_i64, 0_i64);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let d = p(x - 1, y) + p(x + 1, y) + p(x, y - 1) + p(x, y + 1) - 4 * p(x, y);
            sum += d;
            squares += d * d;
        }
    }
    let count = f64::from((w - 2) * (h - 2));
    (squares as f64 / count - (sum as f64 / count).powi(2)).max(0.0)
}

pub fn analyze_photo(root: &Root, id: &str, version: Option<u32>) -> Result<Value> {
    let (_, version, image) = open_version(root, id, version)?;
    let mut result = json!(analyze(&image));
    result["id"] = json!(id);
    result["version"] = json!(version.n);
    Ok(result)
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub id: String,
    pub version: Option<u32>,
}

pub struct Sheet {
    pub image: DynamicImage,
    /// Row-major order, with even initially implicit version numbers resolved.
    pub frames: Vec<Frame>,
}

const WIDTH: u32 = 320;
const PHOTO_HEIGHT: u32 = 208;
const HEIGHT: u32 = PHOTO_HEIGHT + 40;
pub const MAX_FRAMES: usize = 64;
pub const MAX_COLUMNS: u32 = 8;

pub fn contact_sheet(root: &Root, frames: &[Frame], columns: Option<u32>) -> Result<Sheet> {
    if !(1..=MAX_FRAMES).contains(&frames.len()) {
        return Err(Error::BadInput(format!("expected 1..{MAX_FRAMES} frames")));
    }
    let count = frames.len() as u32;
    let columns = columns.unwrap_or_else(|| f64::from(count).sqrt().ceil() as u32);
    if !(1..=MAX_COLUMNS).contains(&columns) {
        return Err(Error::BadInput(format!(
            "expected 1..{MAX_COLUMNS} columns"
        )));
    }
    let columns = columns.min(count);
    let mut sheet = RgbImage::from_pixel(
        columns * WIDTH,
        count.div_ceil(columns) * HEIGHT,
        Rgb([22; 3]),
    );
    let mut resolved = Vec::with_capacity(frames.len());
    for (i, frame) in frames.iter().enumerate() {
        let (_, version, image) = open_version(root, &frame.id, frame.version)?;
        let x = i as u32 % columns * WIDTH;
        let y = i as u32 / columns * HEIGHT + 8;
        let thumb = image.thumbnail(WIDTH - 16, PHOTO_HEIGHT).to_rgba8();
        let left = x + (WIDTH - thumb.width()) / 2;
        let top = y + (PHOTO_HEIGHT - thumb.height()) / 2;
        for (dx, dy, p) in thumb.enumerate_pixels() {
            let a = u32::from(p[3]);
            sheet[(left + dx, top + dy)] = Rgb(std::array::from_fn(|i| {
                ((u32::from(p[i]) * a + 255 * (255 - a) + 127) / 255) as u8
            }));
        }
        label(
            &mut sheet,
            x,
            y + PHOTO_HEIGHT + 8,
            &format!("{} v{}", frame.id, version.n),
        )?;
        resolved.push(Frame {
            id: frame.id.clone(),
            version: Some(version.n),
        });
    }
    Ok(Sheet {
        image: DynamicImage::ImageRgb8(sheet),
        frames: resolved,
    })
}

// IDs are ASCII alphanumeric. A bundled bitmap font keeps the CLI independent of system fonts.
fn label(sheet: &mut RgbImage, x: u32, y: u32, text: &str) -> Result<()> {
    let chars = text.len() as u32;
    let scale = ((WIDTH - 16) / (8 * chars)).min(2);
    if scale == 0 {
        return Err(Error::BadInput(
            "photo ID too long for contact sheet".into(),
        ));
    }
    let left = x + (WIDTH - chars * 8 * scale) / 2;
    for (i, c) in text.chars().enumerate() {
        if let Some(glyph) = BASIC_FONTS.get(c) {
            for dy in 0..8 * scale {
                let row = glyph[(dy / scale) as usize];
                for dx in 0..8 * scale {
                    if row & (1 << (dx / scale)) != 0 {
                        sheet[(left + i as u32 * 8 * scale + dx, y + dy)] = Rgb([242; 3]);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumo_core::testing::{fixture_root, FIXTURE_PHOTOS};

    #[test]
    fn metrics_track_exposure_clipping_cast_and_edges() {
        let flat = |p| DynamicImage::ImageRgb8(RgbImage::from_pixel(5, 5, Rgb(p)));
        let black = analyze(&flat([0; 3]));
        assert_eq!(black.shadow_clip_pct, 100.0);
        assert!(black.ev_offset.is_finite() && black.ev_offset > 0.0);
        let white = analyze(&flat([255; 3]));
        assert_eq!(white.highlight_clip_pct, 100.0);
        assert!(white.ev_offset < 0.0);
        let gray = analyze(&flat([118; 3]));
        assert_eq!(gray.histogram[7], 25);
        assert_eq!(gray.rgb_cast, [0.0; 3]);
        assert!(gray.ev_offset.abs() < 0.03);
        assert_eq!(gray.sharpness, 0.0);
        assert_eq!(analyze(&flat([120, 90, 90])).rgb_cast, [20.0, -10.0, -10.0]);
        let edges = DynamicImage::ImageRgb8(RgbImage::from_fn(6, 4, |x, y| {
            Rgb([if (x + y) % 2 == 0 { 255 } else { 0 }; 3])
        }));
        let report = analyze(&edges);
        assert!(report.sharpness > 0.0);
        assert_eq!(report.shadow_clip_pct, 50.0);
        assert_eq!(report.highlight_clip_pct, 50.0);
        assert_eq!(
            analyze(&DynamicImage::new_rgba8(1, 1)).highlight_clip_pct,
            100.0
        );
    }

    #[test]
    fn sheet_pins_versions_and_renders_distinct_labels() {
        let t = fixture_root();
        let root = Root::new(t.path());
        let id = FIXTURE_PHOTOS[0];
        let frame = |version| Frame {
            id: id.into(),
            version,
        };
        let sheet = contact_sheet(&root, &[frame(Some(0)), frame(None)], Some(2)).unwrap();
        assert_eq!(sheet.image.dimensions(), (WIDTH * 2, HEIGHT));
        assert_eq!(sheet.frames[0].version, Some(0));
        assert_eq!(
            sheet.frames[1].version,
            Some(root.load_meta(id).unwrap().current)
        );
        let labels = |x| sheet.image.crop_imm(x, HEIGHT - 24, WIDTH, 16).to_rgb8();
        assert_ne!(labels(0), labels(WIDTH));
        assert!(labels(0).pixels().any(|p| p[0] > 200));
        assert!(contact_sheet(&root, &[], None).is_err());
        assert!(contact_sheet(&root, &[frame(None)], Some(0)).is_err());
        assert!(contact_sheet(&root, &[frame(Some(999))], None).is_err());
    }
}
