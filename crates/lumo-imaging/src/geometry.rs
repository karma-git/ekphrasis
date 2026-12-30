//! Flip, rotate, crop and resize (port of `tools.rotated_canvas`, `inscribed_rect`, `geometry`).

use image::{imageops, DynamicImage};

use crate::ops::Ops;
use crate::resample::{self, Filter};

/// Only 8-bit RGB or RGBA inside the tools, like Pillow `convert("RGB"/"RGBA")`.
pub fn normalize(im: DynamicImage) -> DynamicImage {
    match im {
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_) => im,
        other if other.color().has_alpha() => DynamicImage::ImageRgba8(other.into_rgba8()),
        other => DynamicImage::ImageRgb8(other.into_rgb8()),
    }
}

/// Python `round()`: half to even.
pub fn py_round(v: f64) -> f64 {
    v.round_ties_even()
}

pub fn rotated_canvas(im: &DynamicImage, ops: &Ops) -> DynamicImage {
    let mut im = normalize(im.clone());
    if ops.flip_h {
        im = im.fliph();
    }
    if ops.flip_v {
        im = im.flipv();
    }
    let r = ops.rotate;
    if r == 90.0 {
        im = im.rotate90();
    } else if r == 180.0 {
        im = im.rotate180();
    } else if r == 270.0 {
        im = im.rotate270();
    } else if r != 0.0 {
        // Cropper rotates clockwise, Pillow counter-clockwise
        im = match im {
            DynamicImage::ImageRgba8(rgba) => {
                DynamicImage::ImageRgba8(resample::rotate_rgba(&rgba, -r))
            }
            other => DynamicImage::ImageRgb8(resample::rotate_rgb(&other.into_rgb8(), -r)),
        };
    }
    im
}

/// Largest axis-aligned rectangle inside a `w×h` rectangle rotated by `angle_deg` (no empty corners).
pub fn inscribed_rect(w: f64, h: f64, angle_deg: f64) -> (f64, f64) {
    let a = angle_deg.to_radians();
    let (sin_a, cos_a) = (a.sin().abs(), a.cos().abs());
    let (long, short) = if w >= h { (w, h) } else { (h, w) };
    if short <= 2.0 * sin_a * cos_a * long || (sin_a - cos_a).abs() < 1e-10 {
        let x = 0.5 * short;
        return if w >= h {
            (x / sin_a, x / cos_a)
        } else {
            (x / cos_a, x / sin_a)
        };
    }
    let cos_2a = cos_a * cos_a - sin_a * sin_a;
    (
        (w * cos_a - h * sin_a) / cos_2a,
        (h * cos_a - w * sin_a) / cos_2a,
    )
}

/// Downscale so the long side fits, like `Image.thumbnail((side, side), LANCZOS)`.
pub fn fit_long_side(im: DynamicImage, side: u32) -> DynamicImage {
    let Some((nw, nh)) = resample::thumbnail_size(im.width(), im.height(), side, side) else {
        return im;
    };
    match im {
        DynamicImage::ImageRgba8(rgba) => {
            DynamicImage::ImageRgba8(resample::resize_rgba(&rgba, nw, nh, Filter::Lanczos))
        }
        other => DynamicImage::ImageRgb8(resample::resize_rgb(
            &other.into_rgb8(),
            nw,
            nh,
            Filter::Lanczos,
        )),
    }
}

pub fn geometry(im: &DynamicImage, ops: &Ops) -> DynamicImage {
    let mut im = rotated_canvas(im, ops);
    if let Some(c) = ops.crop {
        let (cw, ch) = (f64::from(im.width()), f64::from(im.height()));
        let x0 = (py_round(c.x * cw) as u32).min(im.width().saturating_sub(1));
        let y0 = (py_round(c.y * ch) as u32).min(im.height().saturating_sub(1));
        let w = py_round(c.w * cw).max(1.0) as u32;
        let mut h = py_round(c.h * ch).max(1.0) as u32;
        if let Some(aspect) = c.aspect {
            h = py_round(f64::from(w) / aspect).max(1.0) as u32;
        }
        let x1 = (x0 + w).min(im.width());
        let y1 = (y0 + h).min(im.height());
        im = match im {
            DynamicImage::ImageRgba8(ref rgba) => DynamicImage::ImageRgba8(
                imageops::crop_imm(rgba, x0, y0, x1 - x0, y1 - y0).to_image(),
            ),
            ref other => {
                let rgb = other.to_rgb8();
                DynamicImage::ImageRgb8(
                    imageops::crop_imm(&rgb, x0, y0, x1 - x0, y1 - y0).to_image(),
                )
            }
        };
    }
    if let Some(side) = ops.max_side {
        im = fit_long_side(im, side);
    }
    im
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inscribed_rect_matches_python() {
        // tools.inscribed_rect(96, 64, 12) == (73.13..., 45.43...)
        let (w, h) = inscribed_rect(96.0, 64.0, 12.0);
        assert!(
            (w - 88.2231).abs() < 1e-3 && (h - 46.6774).abs() < 1e-3,
            "{w} {h}"
        );
        let (w, h) = inscribed_rect(10.0, 10.0, 45.0);
        assert!((w - 7.071).abs() < 0.01 && (h - 7.071).abs() < 0.01);
    }

    #[test]
    fn python_rounding_is_half_even() {
        assert_eq!(py_round(2.5), 2.0);
        assert_eq!(py_round(3.5), 4.0);
    }
}
