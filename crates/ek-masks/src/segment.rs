use ek_core::{Error, Result};
use ek_imaging::resample::{resize_gray, resize_rgb, Filter};
use image::{DynamicImage, GrayImage, Luma};

use crate::runtime::{Log, Segmenter, TensorData};

/// Adapt the local segmenters to the recipe interpreter. Detector gating
/// avoids turning the human network's normalized noise into a people mask.
pub fn recipe_mask(
    engine: &dyn Segmenter,
    source: ek_imaging::recipe::MaskSource,
    im: &DynamicImage,
) -> Result<GrayImage> {
    use ek_imaging::recipe::MaskSource;
    match source {
        MaskSource::Subject => subject_mask(engine, im, None),
        MaskSource::People => {
            let (mut labels, _) = people_instances(engine, im, None)?;
            for label in labels.iter_mut() {
                if *label != 0 {
                    *label = 255;
                }
            }
            Ok(labels)
        }
    }
}

pub fn segment(
    engine: &dyn Segmenter,
    key: &str,
    im: &DynamicImage,
    size: u32,
    mean: [f32; 3],
    std: [f32; 3],
    log: Log<'_>,
) -> Result<GrayImage> {
    if size == 0 || im.width() == 0 || im.height() == 0 || std.contains(&0.0) {
        return Err(Error::BadInput(
            "invalid segmentation dimensions or standard deviation".into(),
        ));
    }
    let rgb = resize_rgb(&im.to_rgb8(), size, size, Filter::Lanczos);
    let max = f32::from(*rgb.as_raw().iter().max().unwrap()).max(1e-6);
    let count = (size * size) as usize;
    let mut values = vec![0.0; count * 3];
    for (i, p) in rgb.pixels().enumerate() {
        for c in 0..3 {
            values[c * count + i] = (f32::from(p[c]) / max - mean[c]) / std[c];
        }
    }
    let out = engine.infer(
        key,
        &[TensorData {
            shape: vec![1, 3, i64::from(size), i64::from(size)],
            values,
        }],
        log,
    )?;
    if out.shape.len() < 2 {
        return Err(Error::Image("invalid segmentation tensor".into()));
    }
    let h = u32::try_from(out.shape[out.shape.len() - 2])
        .map_err(|_| Error::Image("invalid mask height".into()))?;
    let w = u32::try_from(out.shape[out.shape.len() - 1])
        .map_err(|_| Error::Image("invalid mask width".into()))?;
    let count = (w as usize)
        .checked_mul(h as usize)
        .filter(|n| *n > 0 && *n <= out.values.len())
        .ok_or_else(|| Error::Image("invalid segmentation tensor size".into()))?;
    let values = &out.values[..count];
    if values.iter().any(|v| !v.is_finite()) {
        return Err(Error::Image("non-finite segmentation output".into()));
    }
    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let bytes = values
        .iter()
        .map(|v| ((v - min) / (max - min).max(1e-6) * 255.0) as u8)
        .collect();
    Ok(resize_gray(
        &GrayImage::from_raw(w, h, bytes).unwrap(),
        im.width(),
        im.height(),
        Filter::Bilinear,
    ))
}

pub fn people_mask(engine: &dyn Segmenter, im: &DynamicImage, log: Log<'_>) -> Result<GrayImage> {
    segment(
        engine,
        "people",
        im,
        320,
        [0.485, 0.456, 0.406],
        [0.229, 0.224, 0.225],
        log,
    )
}
pub fn subject_mask(engine: &dyn Segmenter, im: &DynamicImage, log: Log<'_>) -> Result<GrayImage> {
    segment(engine, "subject", im, 1024, [0.5; 3], [1.0; 3], log)
}

#[derive(Debug, Clone, Copy)]
pub struct Detection {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub score: f32,
}

pub fn detect_people(
    engine: &dyn Segmenter,
    im: &DynamicImage,
    conf: f32,
    log: Log<'_>,
) -> Result<Vec<Detection>> {
    if im.width() == 0 || im.height() == 0 {
        return Err(Error::BadInput("empty image".into()));
    }
    let r = (640.0 / im.width() as f32).min(640.0 / im.height() as f32);
    let (w, h) = (
        (im.width() as f32 * r) as u32,
        (im.height() as f32 * r) as u32,
    );
    let small = resize_rgb(&im.to_rgb8(), w.max(1), h.max(1), Filter::Bilinear);
    let mut values = vec![114.0; 3 * 640 * 640];
    for (x, y, p) in small.enumerate_pixels() {
        for c in 0..3 {
            values[c * 640 * 640 + y as usize * 640 + x as usize] = f32::from(p[2 - c]);
        }
    }
    let output = engine.infer(
        "detector",
        &[TensorData {
            shape: vec![1, 3, 640, 640],
            values,
        }],
        log,
    )?;
    decode_detections(&output, im.width(), im.height(), conf)
}

pub fn decode_detections(output: &TensorData, w: u32, h: u32, conf: f32) -> Result<Vec<Detection>> {
    let cols = usize::try_from(output.shape.last().copied().unwrap_or(0)).unwrap_or(0);
    if cols < 6 || cols.checked_mul(8400) != Some(output.values.len()) || w == 0 || h == 0 {
        return Err(Error::Image("invalid YOLOX tensor".into()));
    }
    let ratio = (640.0 / w as f32).min(640.0 / h as f32);
    let mut boxes = Vec::new();
    let mut index = 0;
    for stride in [8, 16, 32] {
        let side = 640 / stride;
        for gy in 0..side {
            for gx in 0..side {
                let row = &output.values[index * cols..(index + 1) * cols];
                index += 1;
                let score = row[4] * row[5];
                if !score.is_finite() || score <= conf {
                    continue;
                }
                let cx = (row[0] + gx as f32) * stride as f32 / ratio;
                let cy = (row[1] + gy as f32) * stride as f32 / ratio;
                let bw = row[2].exp() * stride as f32 / ratio;
                let bh = row[3].exp() * stride as f32 / ratio;
                let b = Detection {
                    x0: cx - bw / 2.0,
                    y0: cy - bh / 2.0,
                    x1: cx + bw / 2.0,
                    y1: cy + bh / 2.0,
                    score,
                };
                if [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()) {
                    boxes.push(b);
                }
            }
        }
    }
    boxes.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut picked: Vec<Detection> = Vec::new();
    for b in boxes {
        let overlap = |a: &Detection| {
            let inter = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0)
                * (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
            inter / ((a.x1 - a.x0) * (a.y1 - a.y0) + (b.x1 - b.x0) * (b.y1 - b.y0) - inter + 1e-6)
        };
        if picked.iter().any(|a| overlap(a) >= 0.45) {
            continue;
        }
        picked.push(b);
    }
    Ok(picked
        .into_iter()
        .filter_map(|b| {
            let b = Detection {
                x0: b.x0.max(0.0),
                y0: b.y0.max(0.0),
                x1: b.x1.min(w as f32),
                y1: b.y1.min(h as f32),
                ..b
            };
            (b.x1 > b.x0 && b.y1 > b.y0).then_some(b)
        })
        .collect())
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Component {
    pub id: u8,
    pub area: f64,
    pub bbox: [f64; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
}

pub fn people_instances(
    engine: &dyn Segmenter,
    im: &DynamicImage,
    log: Log<'_>,
) -> Result<(GrayImage, Vec<Component>)> {
    let (w, h) = (im.width(), im.height());
    let mut found = Vec::new();
    for b in detect_people(engine, im, 0.35, log)? {
        let (bw, bh) = (b.x1 - b.x0, b.y1 - b.y0);
        if bw < 4.0 || bh < 8.0 {
            continue;
        }
        let (px, py) = (bw * 0.15, bh * 0.08);
        let (x0, y0) = ((b.x0 - px).max(0.0) as u32, (b.y0 - py).max(0.0) as u32);
        let (x1, y1) = (
            (b.x1 + px).min(w as f32) as u32,
            (b.y1 + py).min(h as f32) as u32,
        );
        let crop = im.crop_imm(x0, y0, x1 - x0, y1 - y0);
        let soft = people_mask(engine, &crop, log)?;
        let (ix, iy) = ((b.x0 - x0 as f32) as u32, (b.y0 - y0 as f32) as u32);
        let mut mask = GrayImage::from_fn(soft.width(), soft.height(), |x, y| {
            let inside = y >= iy
                && y < iy + bh as u32 + 1
                && x >= ix.saturating_sub((px / 2.0) as u32)
                && x < ix + (bw + px / 2.0) as u32 + 1;
            Luma([if inside && soft.get_pixel(x, y)[0] > 127 {
                255
            } else {
                0
            }])
        });
        let area = mask.pixels().filter(|p| p[0] > 0).count() as f32;
        if area < 0.12 * bw * bh {
            let (cx, cy) = (ix as f32 + bw / 2.0, iy as f32 + bh / 2.0);
            for (x, y, p) in mask.enumerate_pixels_mut() {
                p[0] = if ((x as f32 - cx) / (bw * 0.55)).powi(2)
                    + ((y as f32 - cy) / (bh * 0.55)).powi(2)
                    <= 1.0
                {
                    255
                } else {
                    0
                };
            }
        }
        let legs0 = (iy + (bh * 0.72) as u32).min(mask.height());
        let legs1 = (iy + (bh * 0.86) as u32).min(mask.height());
        let columns: Vec<_> = (0..mask.width())
            .filter(|x| (legs0..legs1).any(|y| mask.get_pixel(*x, y)[0] > 0))
            .collect();
        if let (Some(first), Some(last)) = (columns.first(), columns.last()) {
            for y in legs1..(iy + (bh * 1.03) as u32).min(mask.height()) {
                for x in first.saturating_sub(2)..(last + 3).min(mask.width()) {
                    mask.put_pixel(x, y, Luma([255]));
                }
            }
        }
        let area =
            mask.pixels().filter(|p| p[0] > 0).count() as f64 / (f64::from(w) * f64::from(h));
        let info = Component {
            id: 0,
            area,
            bbox: [
                f64::from(b.x0) / f64::from(w),
                f64::from(b.y0) / f64::from(h),
                f64::from(bw) / f64::from(w),
                f64::from(bh) / f64::from(h),
            ],
            score: Some((b.score * 100.0).round_ties_even() / 100.0),
        };
        found.push((mask, x0, y0, info));
    }
    found.sort_by(|a, b| b.3.area.total_cmp(&a.3.area));
    found.truncate(250);
    let mut labels = GrayImage::new(w, h);
    for (i, (mask, x0, y0, info)) in found.iter_mut().enumerate().rev() {
        info.id = (i + 1) as u8;
        for (x, y, p) in mask.enumerate_pixels() {
            if p[0] > 0 {
                labels.put_pixel(*x0 + x, *y0 + y, Luma([info.id]));
            }
        }
    }
    let people = found
        .into_iter()
        .map(|(_, _, _, info)| info)
        .collect::<Vec<_>>();
    if let Some(log) = log {
        log(&format!("Найдено людей: {}", people.len()));
    }
    Ok((labels, people))
}
