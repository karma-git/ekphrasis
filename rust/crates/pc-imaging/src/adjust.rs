//! Light and colour sliders (port of `tools.adjust_array` / `adjust_image`).

use image::{DynamicImage, RgbImage};

use crate::geometry::normalize;
use crate::ops::{Adj, Ops};

pub fn luma(p: [f32; 3]) -> f32 {
    p[0] * 0.2126 + p[1] * 0.7152 + p[2] * 0.0722
}

/// Adjust one sRGB pixel in 0..1; result is clipped to 0..1.
pub fn adjust_pixel(mut x: [f32; 3], a: &AdjValues) -> [f32; 3] {
    if a.temperature != 0.0 || a.tint != 0.0 {
        let (t, m) = (a.temperature / 100.0, a.tint / 100.0);
        x[0] *= 1.0 + 0.18 * t;
        x[2] *= 1.0 - 0.18 * t;
        x[1] *= 1.0 - 0.12 * m;
    }
    if a.exposure != 0.0 {
        let gain = 2f32.powf(a.exposure);
        for c in &mut x {
            *c = (c.max(0.0).powf(2.2) * gain).powf(1.0 / 2.2);
        }
    }
    if a.highlights != 0.0 || a.shadows != 0.0 {
        let l = luma(x).max(1e-4);
        let lc = l.clamp(0.0, 1.0);
        let new = l
            + a.shadows / 100.0 * 0.35 * (1.0 - lc).powi(3) * (1.0 + lc)
            + a.highlights / 100.0 * 0.35 * lc.powi(3) * (2.0 - lc);
        let k = new.max(0.0) / l;
        for c in &mut x {
            *c *= k;
        }
    }
    if a.contrast != 0.0 {
        let c = a.contrast / 100.0;
        for v in &mut x {
            *v = v.clamp(0.0, 1.0);
            if c > 0.0 {
                let s = *v * *v * (3.0 - 2.0 * *v);
                *v += (s - *v) * c * 1.6;
            } else {
                *v = 0.5 + (*v - 0.5) * (1.0 + c * 0.6);
            }
        }
    }
    if a.saturation != 0.0 || a.vibrance != 0.0 {
        let l = luma(x);
        let mut k = 1.0 + a.saturation / 100.0;
        if a.vibrance != 0.0 {
            let max = x[0].max(x[1]).max(x[2]);
            let min = x[0].min(x[1]).min(x[2]);
            let sat = (max - min).clamp(0.0, 1.0);
            k *= 1.0 + a.vibrance / 100.0 * (1.0 - sat) * 0.9;
        }
        for c in &mut x {
            *c = l + (*c - l) * k;
        }
    }
    x.map(|c| c.clamp(0.0, 1.0))
}

/// Slider values as f32, zero when absent.
#[derive(Debug, Clone, Copy, Default)]
pub struct AdjValues {
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    pub vibrance: f32,
}

impl From<&Adj> for AdjValues {
    fn from(adj: &Adj) -> Self {
        let g = |k| adj.get(k) as f32;
        Self {
            exposure: g("exposure"),
            contrast: g("contrast"),
            highlights: g("highlights"),
            shadows: g("shadows"),
            temperature: g("temperature"),
            tint: g("tint"),
            saturation: g("saturation"),
            vibrance: g("vibrance"),
        }
    }
}

/// Adjust RGB channels in 0..255 bytes, leaving alpha alone.
pub fn adjust_image(im: DynamicImage, adj: &Adj) -> DynamicImage {
    if adj.is_empty() {
        return im;
    }
    let a = AdjValues::from(adj);
    let to8 = |v: f32| (v * 255.0 + 0.5) as u8;
    let apply = |p: &mut [u8]| {
        let x = [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0);
        let y = adjust_pixel(x, &a);
        p[0] = to8(y[0]);
        p[1] = to8(y[1]);
        p[2] = to8(y[2]);
    };
    match normalize(im) {
        DynamicImage::ImageRgba8(mut rgba) => {
            rgba.pixels_mut().for_each(|p| apply(&mut p.0));
            DynamicImage::ImageRgba8(rgba)
        }
        other => {
            let mut rgb: RgbImage = other.into_rgb8();
            rgb.pixels_mut().for_each(|p| apply(&mut p.0));
            DynamicImage::ImageRgb8(rgb)
        }
    }
}

/// Geometry then light and colour, like `tools.render`.
pub fn render(im: &DynamicImage, ops: &Ops) -> DynamicImage {
    adjust_image(crate::geometry::geometry(im, ops), &ops.adj)
}
