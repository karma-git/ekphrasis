//! "Авто" slider suggestions and smart crop (port of `tools.auto_adjust`, `_importance`,
//! `_window_weight`, `smart_crop`; the crop is a smartcrop.js-style saliency search).

use image::DynamicImage;

use crate::adjust::luma;
use crate::geometry::{inscribed_rect, py_round, rotated_canvas};
use crate::ops::{Adj, Crop, Ops};
use crate::resample::{self, Filter};

/// Pixels as rows of 0..1 RGB, row-major.
struct Grid {
    w: usize,
    h: usize,
    px: Vec<[f64; 3]>,
}

impl Grid {
    fn from_rgb(im: &image::RgbImage) -> Self {
        Self {
            w: im.width() as usize,
            h: im.height() as usize,
            px: im
                .pixels()
                .map(|p| p.0.map(|c| f64::from(c) / 255.0))
                .collect(),
        }
    }
}

fn luma64(p: [f64; 3]) -> f64 {
    f64::from(luma(p.map(|c| c as f32)))
}

/// `np.percentile` with linear interpolation.
pub fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = q / 100.0 * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    sorted[lo] + (sorted[hi] - sorted[lo]) * (idx - lo as f64)
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

fn round_to(v: f64, digits: i32) -> f64 {
    let m = 10f64.powi(digits);
    py_round(v * m) / m
}

/// Suggested slider values: exposure from median brightness, white balance from bright
/// near-neutral pixels, contrast from the tonal spread. Strong casts are left alone.
pub fn auto_adjust(im: &DynamicImage) -> Adj {
    let rgb = im.to_rgb8();
    let rgb = match resample::thumbnail_size(rgb.width(), rgb.height(), 400, 400) {
        Some((w, h)) => resample::resize_rgb(&rgb, w, h, Filter::Bicubic),
        None => rgb,
    };
    let g = Grid::from_rgb(&rgb);
    let l: Vec<f64> = g.px.iter().map(|p| luma64(*p)).collect();
    let ls = sorted(l.clone());
    let med = percentile(&ls, 50.0);
    let ev = ((0.42f64.powf(2.2).max(1e-4)) / med.powf(2.2).max(1e-4)).log2() * 0.45;

    let p60 = percentile(&ls, 60.0);
    let spread_of = |p: &[f64; 3]| {
        p.iter().cloned().fold(f64::MIN, f64::max) - p.iter().cloned().fold(f64::MAX, f64::min)
    };
    let pick = |f: &dyn Fn(usize) -> bool| -> Vec<[f64; 3]> {
        (0..g.px.len()).filter(|&i| f(i)).map(|i| g.px[i]).collect()
    };
    let hi = pick(&|i| l[i] > p60 && l[i] < 0.97 && spread_of(&g.px[i]) < 0.25);
    let mut px = if hi.len() > 200 {
        hi
    } else {
        pick(&|i| l[i] > 0.08 && l[i] < 0.92)
    };
    if px.len() < 50 {
        px = g.px.clone();
    }
    let n = px.len().max(1) as f64;
    let mean = |c: usize| px.iter().map(|p| p[c]).sum::<f64>() / n;
    let (r, gg, b) = (mean(0), mean(1), mean(2));
    let mut temp = (b - r) / (0.18 * (r + b) + 1e-6) * 100.0 * 0.5;
    let mut tint = (1.0 - ((r + b) / 2.0) / (gg + 1e-6)) / 0.12 * 100.0 * 0.5;
    temp *= (-(temp / 40.0).powi(2)).exp();
    tint *= (-(tint / 25.0).powi(2)).exp();
    let spread = percentile(&ls, 98.0) - percentile(&ls, 2.0);
    let contrast = if spread > 0.8 {
        0.0
    } else {
        ((0.8 - spread) * 50.0).min(25.0)
    };

    let out = [
        ("exposure", round_to(ev.clamp(-0.8, 0.8), 2)),
        ("temperature", py_round(temp.clamp(-30.0, 30.0))),
        ("tint", py_round(tint.clamp(-20.0, 20.0))),
        ("contrast", py_round(contrast)),
    ];
    Adj(out
        .into_iter()
        .filter(|(k, v)| v.abs() >= if *k == "exposure" { 0.05 } else { 2.0 })
        .map(|(k, v)| (k.to_owned(), v))
        .collect())
}

/// Saliency: edges, skin-like colours and saturation, box-blurred.
fn importance(g: &Grid) -> Vec<f64> {
    let (w, h) = (g.w, g.h);
    let l: Vec<f64> = g.px.iter().map(|p| luma64(*p)).collect();
    let at = |x: usize, y: usize| l[y * w + x];
    // np.gradient: central differences inside, one-sided at the borders
    let grad = |i: usize, n: usize, f: &dyn Fn(usize) -> f64| -> f64 {
        if n < 2 {
            0.0
        } else if i == 0 {
            f(1) - f(0)
        } else if i == n - 1 {
            f(n - 1) - f(n - 2)
        } else {
            (f(i + 1) - f(i - 1)) / 2.0
        }
    };
    let mut edge = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let gx = grad(x, w, &|i| at(i, y));
            let gy = grad(y, h, &|j| at(x, j));
            edge[y * w + x] = gx.hypot(gy);
        }
    }
    let p99 = percentile(&sorted(edge.clone()), 99.0);
    let skin_ref = [0.78, 0.57, 0.44].map(|v| v / (0.78 + 0.57 + 0.44));
    let mut e: Vec<f64> = (0..w * h)
        .map(|i| {
            let p = g.px[i];
            let li = l[i];
            let edge = (edge[i] / (p99 + 1e-6)).clamp(0.0, 1.0);
            let s = p[0] + p[1] + p[2] + 1e-6;
            let dist = ((p[0] / s - skin_ref[0]).powi(2)
                + (p[1] / s - skin_ref[1]).powi(2)
                + (p[2] / s - skin_ref[2]).powi(2))
            .sqrt();
            let (r, gg, b) = (p[0], p[1], p[2]);
            let skin_like = r > gg + 0.06 && gg > b && r - b > 0.15 && li > 0.2 && li < 0.95;
            let skin = if skin_like {
                (1.0 - dist * 18.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let max = r.max(gg).max(b);
            let min = r.min(gg).min(b);
            let sat = if li > 0.05 && li < 0.9 {
                ((max - min - 0.25) * 2.0).clamp(0.0, 1.0)
            } else {
                0.0
            };
            edge * 0.7 + skin + sat * 0.6
        })
        .collect();
    // np.convolve(row, ones(5)/5, "same") along rows, then columns (zero padding)
    let blur = |src: &[f64], len: usize, get: &dyn Fn(usize) -> usize| -> Vec<f64> {
        (0..len)
            .map(|i| {
                (i.saturating_sub(2)..(i + 3).min(len))
                    .map(|j| src[get(j)])
                    .sum::<f64>()
                    / 5.0
            })
            .collect()
    };
    for y in 0..h {
        let row = blur(&e, w, &|x| y * w + x);
        e[y * w..(y + 1) * w].copy_from_slice(&row);
    }
    for x in 0..w {
        let col = blur(&e, h, &|y| y * w + x);
        for (y, v) in col.into_iter().enumerate() {
            e[y * w + x] = v;
        }
    }
    e
}

fn linspace(a: f64, b: f64, n: usize) -> Vec<f64> {
    match n {
        0 => vec![],
        1 => vec![a],
        _ => {
            let step = (b - a) / (n - 1) as f64;
            (0..n)
                .map(|i| if i == n - 1 { b } else { a + i as f64 * step })
                .collect()
        }
    }
}

/// Weight inside a crop window: bonus on the rule-of-thirds lines, penalty in a thin border
/// band so cutting through an object costs score.
fn window_weight(w: usize, h: usize) -> Vec<f64> {
    let thirds = |t: f64| {
        (-(t - 1.0 / 3.0).powi(2) / 0.01)
            .exp()
            .max((-(t - 2.0 / 3.0).powi(2) / 0.01).exp())
    };
    let border = |t: f64| (t.min(1.0 - t) / 0.06).clamp(0.0, 1.0) * 2.0 - 1.0;
    let (u, v) = (linspace(0.0, 1.0, w), linspace(0.0, 1.0, h));
    let mut out = Vec::with_capacity(w * h);
    for &vy in &v {
        for &ux in &u {
            let b = border(vy).min(border(ux));
            out.push(if b > 0.0 {
                b * (1.0 + 0.6 * thirds(vy) * thirds(ux))
            } else {
                b * 1.5
            });
        }
    }
    out
}

/// Best crop window (fractions of the rotated canvas) for `aspect = w/h`.
pub fn smart_crop(im: &DynamicImage, ops: &Ops, aspect: f64) -> Crop {
    let mut no_crop = ops.clone();
    no_crop.crop = None;
    no_crop.max_side = None;
    let canvas = rotated_canvas(&DynamicImage::ImageRgb8(im.to_rgb8()), &no_crop).to_rgb8();
    let (w0, h0) = (f64::from(canvas.width()), f64::from(canvas.height()));
    let scale = 200.0 / w0.max(h0);
    let sw = py_round(w0 * scale).max(1.0) as u32;
    let sh = py_round(h0 * scale).max(1.0) as u32;
    let small = resample::resize_rgb(&canvas, sw, sh, Filter::Bilinear);
    let g = Grid::from_rgb(&small);
    let e = importance(&g);
    let (ws, hs) = (g.w as f64, g.h as f64);
    let (aw, ah) = if ops.rotate % 90.0 != 0.0 {
        let (iw, ih) = inscribed_rect(f64::from(im.width()), f64::from(im.height()), ops.rotate);
        (iw * scale, ih * scale)
    } else {
        (ws, hs)
    };
    let (ax0, ay0) = ((ws - aw) / 2.0, (hs - ah) / 2.0);
    let region_sum = |x0: usize, y0: usize, x1: usize, y1: usize| -> f64 {
        let (x1, y1) = (x1.min(g.w), y1.min(g.h));
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .map(|(x, y)| e[y * g.w + x])
            .sum()
    };
    let total = region_sum(
        ax0 as usize,
        ay0 as usize,
        (ax0 + aw) as usize,
        (ay0 + ah) as usize,
    ) + 1e-6;
    let mut best: (f64, Option<(usize, usize, usize, usize)>) = (-1.0, None);
    for s in [1.0, 0.9, 0.8, 0.7, 0.6] {
        let (w, h) = if aw / ah > aspect {
            (ah * s * aspect, ah * s)
        } else {
            (aw * s, aw * s / aspect)
        };
        let (wi, hi) = ((w as usize).max(2), (h as usize).max(2));
        let wt = window_weight(wi, hi);
        let steps_x = ((aw - wi as f64) / 3.0).trunc().max(1.0) as usize + 1;
        let steps_y = ((ah - hi as f64) / 3.0).trunc().max(1.0) as usize + 1;
        for ix in linspace(ax0, ax0 + aw - wi as f64, steps_x.min(25)) {
            for iy in linspace(ay0, ay0 + ah - hi as f64, steps_y.min(25)) {
                let (x0, y0) = (py_round(ix), py_round(iy));
                if x0 < 0.0 || y0 < 0.0 {
                    continue;
                }
                let (x0, y0) = (x0 as usize, y0 as usize);
                if x0 + wi > g.w || y0 + hi > g.h {
                    continue;
                }
                let mut score = 0.0;
                for y in 0..hi {
                    let row = &e[(y0 + y) * g.w + x0..(y0 + y) * g.w + x0 + wi];
                    let wrow = &wt[y * wi..(y + 1) * wi];
                    score += row.iter().zip(wrow).map(|(a, b)| a * b).sum::<f64>();
                }
                let score = score / total * (0.9 + 0.1 * s);
                if score > best.0 {
                    best = (score, Some((x0, y0, wi, hi)));
                }
            }
        }
    }
    match best.1 {
        None => Crop {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            aspect: None,
        },
        Some((x0, y0, wi, hi)) => Crop {
            x: x0 as f64 / ws,
            y: y0 as f64 / hs,
            w: wi as f64 / ws,
            h: hi as f64 / hs,
            aspect: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_matches_numpy() {
        let v = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(percentile(&v, 50.0), 2.5);
        assert!((percentile(&v, 98.0) - 3.94).abs() < 1e-12);
    }

    #[test]
    fn linspace_matches_numpy() {
        assert_eq!(linspace(1.0, 2.0, 3), [1.0, 1.5, 2.0]);
        assert_eq!(linspace(5.0, 9.0, 1), [5.0]);
    }
}
