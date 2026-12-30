//! Pure geometry for the crop frame and the mask (port of `static/tools.js` and `erase.js`).
//!
//! The crop frame lives in fractions of the rotated canvas, exactly what `Ops.crop` expects.

use image::{GrayImage, Luma};
use lumo_imaging::ops::{Crop, Ops};

/// Rotated canvas size for `w×h` rotated by `deg` (Cropper.js `getData()` frame).
pub fn bbox(w: f64, h: f64, deg: f64) -> (f64, f64) {
    let a = deg.to_radians();
    let (s, c) = (a.sin().abs(), a.cos().abs());
    (w * c + h * s, w * s + h * c)
}

/// Largest axis-aligned rectangle inside `w×h` rotated by `deg` (no empty corners).
pub fn inscribed(w: f64, h: f64, deg: f64) -> (f64, f64) {
    let a = deg.to_radians();
    let (s, c) = (a.sin().abs(), a.cos().abs());
    let w_long = w >= h;
    let (long, short) = if w_long { (w, h) } else { (h, w) };
    if short <= 2.0 * s * c * long || (s - c).abs() < 1e-10 {
        let x = 0.5 * short;
        return if w_long {
            (x / s, x / c)
        } else {
            (x / c, x / s)
        };
    }
    let c2 = c * c - s * s;
    ((w * c - h * s) / c2, (h * c - w * s) / c2)
}

/// Biggest rectangle of `aspect` (w/h) inside `w×h`.
pub fn fit_aspect(w: f64, h: f64, aspect: Option<f64>) -> (f64, f64) {
    match aspect {
        Some(a) if a > 0.0 => {
            if w / h > a {
                (h * a, h)
            } else {
                (w, w / a)
            }
        }
        _ => (w, h),
    }
}

/// Crop frame in fractions of the rotated canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Frame {
    pub const FULL: Frame = Frame {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };
}

/// Centered frame without empty corners for `nw×nh` rotated by `rotate`, as `fullFrame()`.
pub fn full_frame(nw: f64, nh: f64, rotate: f64, aspect: Option<f64>) -> Frame {
    let (big_w, big_h) = bbox(nw, nh, rotate);
    let (w, h) = if rotate % 90.0 != 0.0 {
        inscribed(nw, nh, rotate)
    } else {
        (big_w, big_h)
    };
    let (w, h) = fit_aspect(w, h, aspect);
    Frame {
        x: (big_w - w) / 2.0 / big_w,
        y: (big_h - h) / 2.0 / big_h,
        w: w / big_w,
        h: h / big_h,
    }
}

/// Frame → `Ops.crop`; the full canvas means "no crop".
pub fn frame_to_crop(f: Frame, aspect: Option<f64>) -> Option<Crop> {
    let full = f.x < 1e-4 && f.y < 1e-4 && f.w > 0.9999 && f.h > 0.9999;
    (!full && f.w > 0.001 && f.h > 0.001).then_some(Crop {
        x: f.x,
        y: f.y,
        w: f.w,
        h: f.h,
        aspect,
    })
}

/// Which part of the frame the pointer grabbed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    Move,
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

impl Grip {
    fn edges(self) -> (i8, i8) {
        match self {
            Grip::Move => (0, 0),
            Grip::N => (0, -1),
            Grip::S => (0, 1),
            Grip::E => (1, 0),
            Grip::W => (-1, 0),
            Grip::NE => (1, -1),
            Grip::NW => (-1, -1),
            Grip::SE => (1, 1),
            Grip::SW => (-1, 1),
        }
    }
}

/// Minimum frame side in canvas pixels.
const MIN_SIDE: f64 = 16.0;

/// Drag `grip` of `start` by (`dx`, `dy`) canvas pixels on a `cw×ch` canvas.
/// `aspect` is width/height in pixels; the frame stays inside the canvas.
pub fn drag(
    start: Frame,
    grip: Grip,
    dx: f64,
    dy: f64,
    cw: f64,
    ch: f64,
    aspect: Option<f64>,
) -> Frame {
    let (mut x0, mut y0) = (start.x * cw, start.y * ch);
    let (mut x1, mut y1) = (x0 + start.w * cw, y0 + start.h * ch);
    if grip == Grip::Move {
        let (w, h) = (x1 - x0, y1 - y0);
        let nx = (x0 + dx).clamp(0.0, cw - w);
        let ny = (y0 + dy).clamp(0.0, ch - h);
        return Frame {
            x: nx / cw,
            y: ny / ch,
            w: start.w,
            h: start.h,
        };
    }
    let (ex, ey) = grip.edges();
    let min = MIN_SIDE.min(cw).min(ch);
    match ex {
        1 => x1 = (x1 + dx).clamp(x0 + min, cw),
        -1 => x0 = (x0 + dx).clamp(0.0, x1 - min),
        _ => {}
    }
    match ey {
        1 => y1 = (y1 + dy).clamp(y0 + min, ch),
        -1 => y0 = (y0 + dy).clamp(0.0, y1 - min),
        _ => {}
    }
    if let Some(a) = aspect.filter(|a| *a > 0.0) {
        // Keep the anchor (opposite edge or corner) and fit the aspect inside what is allowed.
        let (mut w, mut h) = (x1 - x0, y1 - y0);
        if ex == 0 {
            w = h * a;
        } else if ey == 0 {
            h = w / a;
        } else if w / h > a {
            w = h * a;
        } else {
            h = w / a;
        }
        let ax = if ex == -1 {
            x1
        } else if ex == 1 {
            x0
        } else {
            (x0 + x1) / 2.0
        };
        let ay = if ey == -1 {
            y1
        } else if ey == 1 {
            y0
        } else {
            (y0 + y1) / 2.0
        };
        let room_w = match ex {
            1 => cw - ax,
            -1 => ax,
            _ => 2.0 * ax.min(cw - ax),
        };
        let room_h = match ey {
            1 => ch - ay,
            -1 => ay,
            _ => 2.0 * ay.min(ch - ay),
        };
        let k = (room_w / w).min(room_h / h).min(1.0);
        w *= k;
        h *= k;
        x0 = match ex {
            1 => ax,
            -1 => ax - w,
            _ => ax - w / 2.0,
        };
        y0 = match ey {
            1 => ay,
            -1 => ay - h,
            _ => ay - h / 2.0,
        };
        x1 = x0 + w;
        y1 = y0 + h;
    }
    Frame {
        x: x0 / cw,
        y: y0 / ch,
        w: (x1 - x0) / cw,
        h: (y1 - y0) / ch,
    }
}

/// Output size shown under the tools, as `updateInfo()`.
pub fn output_size(nw: u32, nh: u32, ops: &Ops) -> (u32, u32) {
    let (big_w, big_h) = bbox(f64::from(nw), f64::from(nh), ops.rotate);
    let (mut w, mut h) = match ops.crop {
        Some(c) => {
            let w = (c.w * big_w).round();
            let h = c.aspect.map_or((c.h * big_h).round(), |a| (w / a).round());
            (w, h)
        }
        None => (big_w.round(), big_h.round()),
    };
    if let Some(m) = ops.max_side.map(f64::from) {
        if w.max(h) > m {
            let k = m / w.max(h);
            w = (w * k).round();
            h = (h * k).round();
        }
    }
    (w as u32, h as u32)
}

/// Where an image of `iw×ih` is drawn inside `bw×bh` with "contain" fit: (x, y, scale).
pub fn contain(bw: f32, bh: f32, iw: f32, ih: f32) -> (f32, f32, f32) {
    if iw <= 0.0 || ih <= 0.0 {
        return (0.0, 0.0, 1.0);
    }
    let k = (bw / iw).min(bh / ih);
    ((bw - iw * k) / 2.0, (bh - ih * k) / 2.0, k)
}

/// Paint (`value` 255) or erase (0) a round stroke from `a` to `b` with `radius` px.
pub fn stroke(mask: &mut GrayImage, a: (f32, f32), b: (f32, f32), radius: f32, value: u8) {
    let r = radius.max(0.5);
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let steps = (len / (r / 3.0).max(0.5)).ceil().max(1.0) as usize;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        stamp(mask, a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, r, value);
    }
}

fn stamp(mask: &mut GrayImage, cx: f32, cy: f32, r: f32, value: u8) {
    let (w, h) = mask.dimensions();
    let x0 = (cx - r).floor().max(0.0) as u32;
    let y0 = (cy - r).floor().max(0.0) as u32;
    let x1 = ((cx + r).ceil() as i64).clamp(0, i64::from(w)) as u32;
    let y1 = ((cy + r).ceil() as i64).clamp(0, i64::from(h)) as u32;
    for y in y0..y1 {
        for x in x0..x1 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            if dx * dx + dy * dy <= r * r {
                mask.put_pixel(x, y, Luma([value]));
            }
        }
    }
}

pub fn mask_is_empty(mask: &GrayImage) -> bool {
    mask.as_raw().iter().all(|v| *v == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn inscribed_matches_tools_js() {
        // Numbers computed with the formulas in static/tools.js.
        let (w, h) = inscribed(6000.0, 4000.0, 10.0);
        assert!(
            (w - 5548.893).abs() < 0.01 && (h - 3083.287).abs() < 0.01,
            "{w} {h}"
        );
        let (w, h) = inscribed(4000.0, 6000.0, -30.0);
        assert!(w > 0.0 && h > 0.0 && w < 4000.0 && h < 6000.0);
        let (w, h) = inscribed(1000.0, 1000.0, 45.0);
        assert!((w - 707.1068).abs() < 1e-3 && (h - 707.1068).abs() < 1e-3);
        let (bw, bh) = bbox(6000.0, 4000.0, 90.0);
        assert!(close(bw, 4000.0) && close(bh, 6000.0));
    }

    #[test]
    fn full_frame_stays_inside_the_inscribed_rect() {
        for (w, h) in [(6000.0, 4000.0), (3000.0, 4500.0), (1000.0, 1000.0)] {
            for rot in [0.0, 7.5, 90.0, 180.0 + 12.0, 270.0 - 44.9] {
                for aspect in [None, Some(1.0), Some(0.8), Some(16.0 / 9.0)] {
                    let f = full_frame(w, h, rot, aspect);
                    let (big_w, big_h) = bbox(w, h, rot);
                    let (iw, ih) = if rot % 90.0 != 0.0 {
                        inscribed(w, h, rot)
                    } else {
                        (big_w, big_h)
                    };
                    assert!(f.w * big_w <= iw + 1.0 && f.h * big_h <= ih + 1.0);
                    assert!(f.x >= 0.0 && f.y >= 0.0 && f.x + f.w <= 1.0 + 1e-9);
                    if let Some(a) = aspect {
                        assert!(((f.w * big_w) / (f.h * big_h) - a).abs() < 1e-6);
                    }
                }
            }
        }
        assert_eq!(frame_to_crop(full_frame(10.0, 10.0, 0.0, None), None), None);
    }

    #[test]
    fn drag_keeps_frame_inside_and_aspect() {
        let start = Frame {
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
        };
        let moved = drag(start, Grip::Move, 10_000.0, -10_000.0, 1000.0, 800.0, None);
        assert!(close(moved.x, 0.5) && close(moved.y, 0.0));
        let grown = drag(start, Grip::SE, 5000.0, 5000.0, 1000.0, 800.0, None);
        assert!(close(grown.x + grown.w, 1.0) && close(grown.y + grown.h, 1.0));
        let tiny = drag(start, Grip::NW, 5000.0, 5000.0, 1000.0, 800.0, None);
        assert!(tiny.w * 1000.0 >= 15.9);
        for grip in [Grip::N, Grip::E, Grip::SE, Grip::NW, Grip::SW, Grip::NE] {
            let f = drag(start, grip, 300.0, 170.0, 1000.0, 800.0, Some(1.0));
            let (w, h) = (f.w * 1000.0, f.h * 800.0);
            assert!((w / h - 1.0).abs() < 1e-6, "{grip:?}");
            assert!(
                f.x >= -1e-9 && f.y >= -1e-9 && f.x + f.w <= 1.0 + 1e-9 && f.y + f.h <= 1.0 + 1e-9
            );
        }
    }

    #[test]
    fn output_size_like_update_info() {
        let ops = Ops {
            rotate: 90.0,
            crop: Some(Crop {
                x: 0.0,
                y: 0.0,
                w: 0.5,
                h: 0.5,
                aspect: Some(1.0),
            }),
            max_side: Some(1000),
            ..Ops::default()
        };
        assert_eq!(output_size(6000, 4000, &ops), (1000, 1000));
        assert_eq!(output_size(600, 400, &Ops::default()), (600, 400));
    }

    #[test]
    fn strokes_paint_and_erase() {
        let mut m = GrayImage::new(100, 60);
        assert!(mask_is_empty(&m));
        stroke(&mut m, (10.0, 10.0), (90.0, 10.0), 5.0, 255);
        assert_eq!(m.get_pixel(50, 10).0[0], 255);
        assert_eq!(m.get_pixel(50, 30).0[0], 0);
        stroke(&mut m, (50.0, 10.0), (50.0, 10.0), 8.0, 0);
        assert_eq!(m.get_pixel(50, 10).0[0], 0);
        assert_eq!(m.get_pixel(20, 10).0[0], 255);
        let (x, y, k) = contain(1000.0, 700.0, 6000.0, 4000.0);
        assert!((k - 1.0 / 6.0).abs() < 1e-6 && x == 0.0 && (y - 16.666_666).abs() < 1e-3);
    }
}
