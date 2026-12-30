//! Pillow-compatible resampling, so manual edits match the Python version pixel for pixel (R2.7).
//!
//! Ported from Pillow's `Resample.c` (separable 8-bit fixed-point convolution), `Geometry.c`
//! (affine transform with bicubic filter) and `Convert.c` (RGBA ⇄ premultiplied RGBa).

use image::{GrayImage, RgbImage, RgbaImage};

const PRECISION_BITS: u32 = 32 - 8 - 2;

#[derive(Clone, Copy)]
pub enum Filter {
    Bilinear,
    Bicubic,
    Lanczos,
}

impl Filter {
    fn support(self) -> f64 {
        match self {
            Filter::Bilinear => 1.0,
            Filter::Bicubic => 2.0,
            Filter::Lanczos => 3.0,
        }
    }
    fn eval(self, x: f64) -> f64 {
        match self {
            Filter::Bilinear => {
                let x = x.abs();
                if x < 1.0 {
                    1.0 - x
                } else {
                    0.0
                }
            }
            Filter::Bicubic => {
                const A: f64 = -0.5;
                let x = x.abs();
                if x < 1.0 {
                    ((A + 2.0) * x - (A + 3.0)) * x * x + 1.0
                } else if x < 2.0 {
                    (((x - 5.0) * x + 8.0) * x - 4.0) * A
                } else {
                    0.0
                }
            }
            Filter::Lanczos => {
                if -3.0 < x && x < 3.0 {
                    sinc(x) * sinc(x / 3.0)
                } else {
                    0.0
                }
            }
        }
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        let x = x * std::f64::consts::PI;
        x.sin() / x
    }
}

/// Integer coefficients for one axis: (first input index, weights) per output pixel.
fn coeffs(in_size: u32, out_size: u32, filter: Filter) -> Vec<(usize, Vec<i64>)> {
    let scale = f64::from(in_size) / f64::from(out_size);
    let filterscale = scale.max(1.0);
    let support = filter.support() * filterscale;
    let ss = 1.0 / filterscale;
    (0..out_size)
        .map(|xx| {
            let center = (f64::from(xx) + 0.5) * scale;
            let xmin = ((center - support + 0.5) as i64).max(0) as usize;
            let xmax = ((center + support + 0.5) as i64).min(i64::from(in_size)) as usize;
            let raw: Vec<f64> = (xmin..xmax)
                .map(|x| filter.eval((x as f64 - center + 0.5) * ss))
                .collect();
            let ww: f64 = raw.iter().sum();
            let k = raw
                .iter()
                .map(|w| {
                    let w = if ww != 0.0 { w / ww } else { *w };
                    let f = w * f64::from(1u32 << PRECISION_BITS);
                    (if w < 0.0 { f - 0.5 } else { f + 0.5 }) as i64
                })
                .collect();
            (xmin, k)
        })
        .collect()
}

fn clip8(v: i64) -> u8 {
    if v >= 1 << (PRECISION_BITS + 8) {
        255
    } else if v <= 0 {
        0
    } else {
        (v >> PRECISION_BITS) as u8
    }
}

/// Resize interleaved 8-bit channels like `Image.resize` (horizontal pass, then vertical).
fn resize_raw<const C: usize>(
    src: &[u8],
    w: u32,
    h: u32,
    nw: u32,
    nh: u32,
    filter: Filter,
) -> Vec<u8> {
    let half = 1i64 << (PRECISION_BITS - 1);
    let mut cur = src.to_vec();
    let (mut cw, ch) = (w, h);
    if nw != w {
        let kx = coeffs(w, nw, filter);
        let mut out = vec![0u8; nw as usize * ch as usize * C];
        for y in 0..ch as usize {
            let row = &cur[y * cw as usize * C..];
            for (xx, (xmin, k)) in kx.iter().enumerate() {
                for c in 0..C {
                    let mut ss = half;
                    for (i, kv) in k.iter().enumerate() {
                        ss += i64::from(row[(xmin + i) * C + c]) * kv;
                    }
                    out[(y * nw as usize + xx) * C + c] = clip8(ss);
                }
            }
        }
        cur = out;
        cw = nw;
    }
    if nh != h {
        let ky = coeffs(h, nh, filter);
        let stride = cw as usize * C;
        let mut out = vec![0u8; stride * nh as usize];
        for (yy, (ymin, k)) in ky.iter().enumerate() {
            for x in 0..stride {
                let mut ss = half;
                for (i, kv) in k.iter().enumerate() {
                    ss += i64::from(cur[(ymin + i) * stride + x]) * kv;
                }
                out[yy * stride + x] = clip8(ss);
            }
        }
        cur = out;
    }
    cur
}

pub fn resize_rgb(im: &RgbImage, nw: u32, nh: u32, filter: Filter) -> RgbImage {
    let raw = resize_raw::<3>(im.as_raw(), im.width(), im.height(), nw, nh, filter);
    RgbImage::from_raw(nw, nh, raw).expect("size")
}

pub fn resize_gray(im: &GrayImage, nw: u32, nh: u32, filter: Filter) -> GrayImage {
    let raw = resize_raw::<1>(im.as_raw(), im.width(), im.height(), nw, nh, filter);
    GrayImage::from_raw(nw, nh, raw).expect("size")
}

pub fn resize_rgba(im: &RgbaImage, nw: u32, nh: u32, filter: Filter) -> RgbaImage {
    let pre = premultiply(im);
    let raw = resize_raw::<4>(pre.as_raw(), im.width(), im.height(), nw, nh, filter);
    unpremultiply(&RgbaImage::from_raw(nw, nh, raw).expect("size"))
}

/// `MULDIV255` from Pillow.
fn muldiv255(a: u8, b: u8) -> u8 {
    let tmp = u32::from(a) * u32::from(b) + 128;
    (((tmp >> 8) + tmp) >> 8) as u8
}

pub fn premultiply(im: &RgbaImage) -> RgbaImage {
    let mut out = im.clone();
    for p in out.pixels_mut() {
        let a = p[3];
        for c in 0..3 {
            p[c] = muldiv255(p[c], a);
        }
    }
    out
}

pub fn unpremultiply(im: &RgbaImage) -> RgbaImage {
    let mut out = im.clone();
    for p in out.pixels_mut() {
        let a = u32::from(p[3]);
        if a != 0 && a != 255 {
            for c in 0..3 {
                p[c] = ((255 * u32::from(p[c])) / a).min(255) as u8;
            }
        }
    }
    out
}

/// Size `Image.thumbnail` picks for a `max × max` box, or `None` when the image already fits.
pub fn thumbnail_size(w: u32, h: u32, max_w: u32, max_h: u32) -> Option<(u32, u32)> {
    if max_w >= w && max_h >= h {
        return None;
    }
    let aspect = f64::from(w) / f64::from(h);
    let (x, y) = (f64::from(max_w), f64::from(max_h));
    let pick = |n: f64, key: &dyn Fn(f64) -> f64| -> u32 {
        let (lo, hi) = (n.floor(), n.ceil());
        let best = if key(lo) <= key(hi) { lo } else { hi };
        (best as u32).max(1)
    };
    Some(if x / y >= aspect {
        (pick(y * aspect, &|n| (aspect - n / y).abs()), max_h)
    } else {
        let key = |n: f64| {
            if n == 0.0 {
                0.0
            } else {
                (aspect - x / n).abs()
            }
        };
        (max_w, pick(x / aspect, &key))
    })
}

// ---------- rotation (Image.rotate with BICUBIC and expand=True) ----------

fn round15(v: f64) -> f64 {
    (v * 1e15).round() / 1e15
}

/// Output size and inverse affine matrix of `Image.rotate(angle_ccw, expand=True)`.
fn rotate_matrix(w: u32, h: u32, angle_ccw: f64) -> ((u32, u32), [f64; 6]) {
    let angle = -angle_ccw.rem_euclid(360.0).to_radians();
    let (wf, hf) = (f64::from(w), f64::from(h));
    let (cx, cy) = (wf / 2.0, hf / 2.0);
    let mut m = [
        round15(angle.cos()),
        round15(angle.sin()),
        0.0,
        round15(-angle.sin()),
        round15(angle.cos()),
        0.0,
    ];
    let t = |m: &[f64; 6], x: f64, y: f64| (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
    let (a, b) = t(&m, -cx, -cy);
    m[2] = a + cx;
    m[5] = b + cy;
    let corners = [(0.0, 0.0), (wf, 0.0), (wf, hf), (0.0, hf)].map(|(x, y)| t(&m, x, y));
    let max_x = corners.iter().map(|c| c.0).fold(f64::MIN, f64::max);
    let min_x = corners.iter().map(|c| c.0).fold(f64::MAX, f64::min);
    let max_y = corners.iter().map(|c| c.1).fold(f64::MIN, f64::max);
    let min_y = corners.iter().map(|c| c.1).fold(f64::MAX, f64::min);
    let nw = (max_x.ceil() - min_x.floor()) as u32;
    let nh = (max_y.ceil() - min_y.floor()) as u32;
    let (a, b) = t(&m, -(f64::from(nw) - wf) / 2.0, -(f64::from(nh) - hf) / 2.0);
    m[2] = a;
    m[5] = b;
    ((nw, nh), m)
}

fn bicubic(v1: f64, v2: f64, v3: f64, v4: f64, d: f64) -> f64 {
    let p1 = v2;
    let p2 = -v1 + v3;
    let p3 = 2.0 * (v1 - v2) + v3 - v4;
    let p4 = -v1 + v2 - v3 + v4;
    p1 + d * (p2 + d * (p3 + d * p4))
}

/// Pillow's `bicubic_filter32RGB` on one channel; `None` outside the source.
fn sample<const C: usize>(
    raw: &[u8],
    w: u32,
    h: u32,
    xin: f64,
    yin: f64,
    out: &mut [u8; 4],
) -> bool {
    if xin < 0.0 || xin >= f64::from(w) || yin < 0.0 || yin >= f64::from(h) {
        return false;
    }
    let (xin, yin) = (xin - 0.5, yin - 0.5);
    let (x, y) = (xin.floor() as i64, yin.floor() as i64);
    let (dx, dy) = (xin - x as f64, yin - y as f64);
    let clip = |v: i64, max: u32| v.clamp(0, i64::from(max) - 1) as usize;
    let xs = [-1, 0, 1, 2].map(|o| clip(x + o, w));
    let ys = [-1, 0, 1, 2].map(|o| clip(y + o, h));
    for (c, slot) in out.iter_mut().enumerate().take(C) {
        let px = |xi: usize, yi: usize| f64::from(raw[(yi * w as usize + xi) * C + c]);
        let rows = ys.map(|yi| {
            bicubic(
                px(xs[0], yi),
                px(xs[1], yi),
                px(xs[2], yi),
                px(xs[3], yi),
                dx,
            )
        });
        let v = bicubic(rows[0], rows[1], rows[2], rows[3], dy);
        *slot = if v <= 0.0 {
            0
        } else if v >= 255.0 {
            255
        } else {
            v as u8
        };
    }
    true
}

fn rotate_raw<const C: usize>(raw: &[u8], w: u32, h: u32, angle_ccw: f64) -> (u32, u32, Vec<u8>) {
    let ((nw, nh), m) = rotate_matrix(w, h, angle_ccw);
    let mut out = vec![0u8; nw as usize * nh as usize * C];
    let mut px = [0u8; 4];
    for y in 0..nh {
        for x in 0..nw {
            let (xo, yo) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let xin = m[0] * xo + m[1] * yo + m[2];
            let yin = m[3] * xo + m[4] * yo + m[5];
            if sample::<C>(raw, w, h, xin, yin, &mut px) {
                let i = (y as usize * nw as usize + x as usize) * C;
                out[i..i + C].copy_from_slice(&px[..C]);
            }
        }
    }
    (nw, nh, out)
}

/// `Image.rotate(angle_ccw, BICUBIC, expand=True, fillcolor=black)`.
pub fn rotate_rgb(im: &RgbImage, angle_ccw: f64) -> RgbImage {
    let (nw, nh, raw) = rotate_raw::<3>(im.as_raw(), im.width(), im.height(), angle_ccw);
    RgbImage::from_raw(nw, nh, raw).expect("size")
}

/// Same for RGBA through premultiplied alpha, transparent fill.
pub fn rotate_rgba(im: &RgbaImage, angle_ccw: f64) -> RgbaImage {
    let pre = premultiply(im);
    let (nw, nh, raw) = rotate_raw::<4>(pre.as_raw(), im.width(), im.height(), angle_ccw);
    unpremultiply(&RgbaImage::from_raw(nw, nh, raw).expect("size"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_sizes_match_pillow() {
        assert_eq!(thumbnail_size(96, 64, 40, 40), Some((40, 27)));
        assert_eq!(thumbnail_size(60, 90, 40, 40), Some((27, 40)));
        assert_eq!(thumbnail_size(30, 30, 40, 40), None);
        assert_eq!(thumbnail_size(1000, 1, 10, 10), Some((10, 1)));
    }

    #[test]
    fn rotate_size_matches_pillow() {
        // Pillow: Image.new("RGB", (96, 64)).rotate(-7.5, expand=True).size == (104, 76)
        assert_eq!(rotate_matrix(96, 64, -7.5).0, (104, 76));
    }

    #[test]
    fn premultiply_round_trip_keeps_opaque_and_clear() {
        let im = RgbaImage::from_raw(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 0]).unwrap();
        assert_eq!(
            unpremultiply(&premultiply(&im)).as_raw(),
            &[10, 20, 30, 255, 0, 0, 0, 0]
        );
    }
}
