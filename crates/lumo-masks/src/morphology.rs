use crate::segment::Component;
use image::{GrayImage, Luma};
use lumo_core::{Error, Result};
use lumo_imaging::geometry::py_round;
use lumo_imaging::resample::{resize_gray, Filter};
use std::collections::VecDeque;

pub fn label_components(
    binary: &GrayImage,
    max_side: u32,
    min_frac: f64,
) -> Result<(GrayImage, Vec<Component>)> {
    let (w, h) = (binary.width(), binary.height());
    if w == 0 || h == 0 || max_side == 0 || !min_frac.is_finite() || min_frac < 0.0 {
        return Err(Error::BadInput("invalid component dimensions".into()));
    }
    let scale = f64::from(w.max(h)) / f64::from(max_side);
    let (sw, sh) = (
        (py_round(f64::from(w) / scale) as u32).max(1),
        (py_round(f64::from(h) / scale) as u32).max(1),
    );
    let small = resize_gray(binary, sw, sh, Filter::Bilinear);
    let mut labels = vec![0usize; (sw * sh) as usize];
    let mut components = Vec::new();
    let mut next = 0;
    for y0 in 0..sh {
        for x0 in 0..sw {
            let index = (y0 * sw + x0) as usize;
            if small.get_pixel(x0, y0)[0] <= 96 || labels[index] != 0 {
                continue;
            }
            next += 1;
            let mut queue = VecDeque::from([(x0, y0)]);
            labels[index] = next;
            let (mut xlo, mut ylo, mut xhi, mut yhi, mut count) = (x0, y0, x0, y0, 0u64);
            while let Some((x, y)) = queue.pop_front() {
                count += 1;
                xlo = xlo.min(x);
                ylo = ylo.min(y);
                xhi = xhi.max(x);
                yhi = yhi.max(y);
                for (xx, yy) in [
                    (x as i64 + 1, y as i64),
                    (x as i64 - 1, y as i64),
                    (x as i64, y as i64 + 1),
                    (x as i64, y as i64 - 1),
                ] {
                    if xx < 0 || yy < 0 || xx >= i64::from(sw) || yy >= i64::from(sh) {
                        continue;
                    }
                    let (xx, yy) = (xx as u32, yy as u32);
                    let index = (yy * sw + xx) as usize;
                    if labels[index] == 0 && small.get_pixel(xx, yy)[0] > 96 {
                        labels[index] = next;
                        queue.push_back((xx, yy));
                    }
                }
            }
            let area = count as f64 / (f64::from(sw) * f64::from(sh));
            if area >= min_frac {
                components.push((
                    next,
                    Component {
                        id: 0,
                        area,
                        bbox: [
                            f64::from(xlo) / f64::from(sw),
                            f64::from(ylo) / f64::from(sh),
                            f64::from(xhi + 1 - xlo) / f64::from(sw),
                            f64::from(yhi + 1 - ylo) / f64::from(sh),
                        ],
                        score: None,
                    },
                ));
            }
        }
    }
    components.sort_by(|a, b| b.1.area.total_cmp(&a.1.area));
    components.truncate(250);
    let mut remap = vec![0u8; next + 1];
    for (i, (label, info)) in components.iter_mut().enumerate() {
        info.id = (i + 1) as u8;
        remap[*label] = info.id;
    }
    let small = GrayImage::from_raw(
        sw,
        sh,
        labels.into_iter().map(|label| remap[label]).collect(),
    )
    .unwrap();
    let mut full = image::imageops::resize(&small, w, h, image::imageops::FilterType::Nearest);
    for (p, b) in full.pixels_mut().zip(binary.pixels()) {
        if b[0] == 0 {
            p[0] = 0;
        }
    }
    Ok((full, components.into_iter().map(|(_, info)| info).collect()))
}

fn max_line(source: &[u8], radius: usize) -> Vec<u8> {
    let mut queue: VecDeque<usize> = VecDeque::new();
    let mut next = 0;
    let mut out = vec![0; source.len()];
    for (i, value) in out.iter_mut().enumerate() {
        let end = (i + radius + 1).min(source.len());
        while next < end {
            while queue.back().is_some_and(|j| source[*j] <= source[next]) {
                queue.pop_back();
            }
            queue.push_back(next);
            next += 1;
        }
        while queue.front().is_some_and(|j| *j < i.saturating_sub(radius)) {
            queue.pop_front();
        }
        *value = source[*queue.front().expect("nonempty window")];
    }
    out
}

pub fn dilate(mask: &GrayImage, px: u32) -> GrayImage {
    let mut px = px.max(1) | 1;
    let mut out = mask.clone();
    while px > 1 {
        let step = px.min(9) | 1;
        let (w, h) = (out.width(), out.height());
        for y in 0..h {
            let line: Vec<_> = (0..w).map(|x| out.get_pixel(x, y)[0]).collect();
            for (x, v) in max_line(&line, (step / 2) as usize).into_iter().enumerate() {
                out.put_pixel(x as u32, y, Luma([v]));
            }
        }
        for x in 0..w {
            let line: Vec<_> = (0..h).map(|y| out.get_pixel(x, y)[0]).collect();
            for (y, v) in max_line(&line, (step / 2) as usize).into_iter().enumerate() {
                out.put_pixel(x, y as u32, Luma([v]));
            }
        }
        px -= step - 1;
    }
    out
}

pub fn protect(mask: &GrayImage, keep: Option<&GrayImage>) -> Result<GrayImage> {
    let mut out = mask.clone();
    if let Some(keep) = keep {
        if keep.dimensions() != mask.dimensions() {
            return Err(Error::BadInput("mask dimensions differ".into()));
        }
        for (p, k) in out.pixels_mut().zip(keep.pixels()) {
            if k[0] > 127 {
                p[0] = 0;
            }
        }
    }
    Ok(out)
}

pub fn crop_box(
    bbox: [f64; 4],
    w: u32,
    h: u32,
    min_side: u32,
    aspects: &[f64],
) -> Result<(u32, u32, u32, u32)> {
    if w == 0
        || h == 0
        || aspects.is_empty()
        || aspects.iter().any(|r| !r.is_finite() || *r <= 0.0)
        || bbox.iter().any(|v| !v.is_finite())
        || bbox[0] > bbox[2]
        || bbox[1] > bbox[3]
    {
        return Err(Error::BadInput("invalid crop box".into()));
    }
    let (cx, cy) = ((bbox[0] + bbox[2]) / 2.0, (bbox[1] + bbox[3]) / 2.0);
    let (mut bw, mut bh) = (
        ((bbox[2] - bbox[0]) * 2.0).max(f64::from(min_side)),
        ((bbox[3] - bbox[1]) * 2.0).max(f64::from(min_side)),
    );
    let aspect = *aspects
        .iter()
        .min_by(|a, b| {
            ((bw / bh) / **a)
                .ln()
                .abs()
                .total_cmp(&((bw / bh) / **b).ln().abs())
        })
        .unwrap();
    if bw / bh < aspect {
        bw = bh * aspect;
    } else {
        bh = bw / aspect;
    }
    let (bw, bh) = (bw.min(f64::from(w)), bh.min(f64::from(h)));
    let (left, top) = (
        (cx - bw / 2.0).max(0.0).min(f64::from(w) - bw) as u32,
        (cy - bh / 2.0).max(0.0).min(f64::from(h) - bh) as u32,
    );
    Ok((left, top, left + bw as u32, top + bh as u32))
}
