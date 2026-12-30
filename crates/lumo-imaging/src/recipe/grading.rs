//! Recipe v3 photographic adjustments on the floating-point working image.

use std::collections::BTreeMap;

use image::{imageops, DynamicImage, ImageBuffer, Luma, Rgb32FImage};
use lumo_core::Result;
use serde::Deserialize;

use super::{bad, finite, hue_rgb, smoothstep};
use crate::adjust::{luma, AdjValues};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Band {
    Red,
    Orange,
    Yellow,
    Green,
    Aqua,
    Blue,
    Purple,
    Magenta,
}

/// Hue is in degrees, saturation and luminance in percent.
#[derive(Debug, Default, Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shift {
    hue: f32,
    saturation: f32,
    luminance: f32,
}

pub(super) fn mixer(bands: BTreeMap<Band, Shift>) -> Result<[Shift; 8]> {
    if bands.is_empty() {
        return Err(bad("hsl needs at least one band"));
    }
    let mut shifts = [Shift::default(); 8];
    for (band, shift) in bands {
        shifts[band as usize] = Shift {
            hue: finite("hue", shift.hue)?.clamp(-180.0, 180.0),
            saturation: finite("saturation", shift.saturation)?.clamp(-100.0, 100.0) / 100.0,
            luminance: finite("luminance", shift.luminance)?.clamp(-100.0, 100.0) / 100.0,
        };
    }
    Ok(shifts)
}

pub(super) fn hsl(rgb: [f32; 3], bands: &[Shift; 8]) -> [f32; 3] {
    let [r, g, b] = rgb;
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    let chroma = hi - lo;
    if chroma < 1e-6 {
        return rgb;
    }
    let h = if hi == r {
        (g - b) / chroma
    } else if hi == g {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    let h = (h * 60.0).rem_euclid(360.0);
    // Interpolate neighbouring bands on the *original* hue circle, wrapping red.
    const CENTRES: [f32; 9] = [0., 30., 60., 120., 180., 240., 270., 300., 360.];
    let i = CENTRES.partition_point(|&c| c <= h).min(8) - 1;
    let t = smoothstep(CENTRES[i], CENTRES[i + 1], h);
    let (a, b) = (bands[i], bands[(i + 1) % 8]);
    let lerp = |x: f32, y: f32| x + t * (y - x);
    let light = (hi + lo) * 0.5;
    let sat = chroma / (1.0 - (2.0 * light - 1.0).abs()).max(1e-6);
    let sat = (sat * (1.0 + lerp(a.saturation, b.saturation))).clamp(0.0, 1.0);
    // Fade the luminance correction near greys to avoid amplifying colour noise.
    let light = light
        + light.min(1.0 - light) * smoothstep(0.0, 0.15, chroma) * lerp(a.luminance, b.luminance);
    let c = (1.0 - (2.0 * light - 1.0).abs()) * sat;
    hue_rgb(h + lerp(a.hue, b.hue)).map(|v| light + c * (v - 0.5))
}

pub(super) fn normalization(image: &DynamicImage, strength: f32) -> AdjValues {
    let suggested = AdjValues::from(&crate::smart::auto_adjust(image));
    AdjValues {
        exposure: suggested.exposure * strength,
        temperature: suggested.temperature * strength,
        tint: suggested.tint * strength,
        ..AdjValues::default()
    }
}

/// Clarity boosts midtone detail. Dehaze uses a broader local contrast scale
/// and estimates the veiling light from the local dark channel.
pub(super) fn local_contrast(work: &mut Rgb32FImage, amount: f32, dehaze: bool) {
    if amount == 0.0 {
        return;
    }
    let sigma = (work.width().max(work.height()) as f32 * if dehaze { 0.025 } else { 0.006 })
        .clamp(1.0, 100.0);
    let level = ImageBuffer::from_fn(work.width(), work.height(), |x, y| {
        let p = work.get_pixel(x, y).0;
        Luma([if dehaze {
            p[0].min(p[1]).min(p[2])
        } else {
            luma(p)
        }])
    });
    let local = imageops::fast_blur(&level, sigma);
    for (p, mean) in work.pixels_mut().zip(local.pixels()) {
        if dehaze {
            // Invert the airlight blend for positive amounts, add haze for negative.
            let veil = (mean[0] * 0.65).min(0.55) * amount;
            p.0 = p.0.map(|v| ((v - veil) / (1.0 - veil)).clamp(0.0, 1.0));
        } else {
            let y = luma(p.0);
            let delta = (y - mean[0]) * amount * 4.0 * y * (1.0 - y);
            p.0 = p.0.map(|v| (v + delta).clamp(0.0, 1.0));
        }
    }
}
