//! LUTs and Lab statistics, matching the Python colour tools.

use std::fmt::Write;
use std::path::Path;

use ek_core::{Error, Result};
use image::{DynamicImage, Rgb, RgbImage, Rgba};

pub const LUT_SIZE: usize = 17;
const CHART: u32 = 1600;
const BLOCK: usize = 14;

#[derive(Clone, Debug)]
pub struct Lut {
    pub size: usize,
    /// Red varies fastest, then green, then blue.
    pub colors: Vec<[f32; 3]>,
}

impl Lut {
    pub fn new(size: usize, colors: Vec<[f32; 3]>) -> Result<Self> {
        if !(2..=256).contains(&size)
            || colors.len() != size.pow(3)
            || colors.iter().flatten().any(|v| !v.is_finite())
        {
            return Err(Error::BadInput("bad .cube file".into()));
        }
        Ok(Self { size, colors })
    }

    pub fn identity(size: usize) -> Result<Self> {
        if !(2..=256).contains(&size) {
            return Err(Error::BadInput("LUT size must be 2..256".into()));
        }
        let colors = (0..size.pow(3))
            .map(|i| {
                [i % size, (i / size) % size, i / (size * size)]
                    .map(|v| v as f32 / (size - 1) as f32)
            })
            .collect();
        Self::new(size, colors)
    }

    pub fn lookup(&self, rgb: [f32; 3]) -> [f32; 3] {
        let x = rgb.map(|v| v.clamp(0.0, 1.0) * (self.size - 1) as f32);
        let lo = x.map(|v| v.floor() as usize);
        let hi = lo.map(|v| (v + 1).min(self.size - 1));
        let f = std::array::from_fn::<_, 3, _>(|i| f64::from(x[i]) - lo[i] as f64);
        let at = |b: usize, g: usize, r: usize, c: usize| {
            f64::from(self.colors[(b * self.size + g) * self.size + r][c])
        };
        std::array::from_fn(|c| {
            let row = |b, g| at(b, g, lo[0], c) * (1.0 - f[0]) + at(b, g, hi[0], c) * f[0];
            let plane = |b| row(b, lo[1]) * (1.0 - f[1]) + row(b, hi[1]) * f[1];
            (plane(lo[2]) * (1.0 - f[2]) + plane(hi[2]) * f[2]) as f32
        })
    }
}

pub fn read_cube(path: &Path) -> Result<Lut> {
    let text = std::fs::read_to_string(path)?;
    let bad = || Error::BadInput("bad .cube file".into());
    let mut size = None;
    let mut colors = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let fields: Vec<_> = line.split_whitespace().collect();
        let Some(first) = fields.first() else {
            continue;
        };
        if first.eq_ignore_ascii_case("TITLE") {
            continue;
        }
        if first.eq_ignore_ascii_case("LUT_3D_SIZE") {
            if size.is_some() || fields.len() != 2 {
                return Err(bad());
            }
            let n = fields[1].parse::<usize>().map_err(|_| bad())?;
            if !(2..=256).contains(&n) {
                return Err(bad());
            }
            size = Some(n);
        } else if first.eq_ignore_ascii_case("DOMAIN_MIN")
            || first.eq_ignore_ascii_case("DOMAIN_MAX")
        {
            let expected = if first.eq_ignore_ascii_case("DOMAIN_MIN") {
                0.0
            } else {
                1.0
            };
            if fields.len() != 4 || fields[1..].iter().any(|v| v.parse::<f32>() != Ok(expected)) {
                return Err(Error::BadInput(
                    "Only a 0..1 input domain is supported for .cube LUTs".into(),
                ));
            }
        } else if first.eq_ignore_ascii_case("LUT_3D_INPUT_RANGE") {
            if fields.len() != 3
                || fields[1].parse::<f32>() != Ok(0.0)
                || fields[2].parse::<f32>() != Ok(1.0)
            {
                return Err(Error::BadInput(
                    "Only a 0..1 input range is supported for .cube LUTs".into(),
                ));
            }
        } else {
            if fields.len() != 3 || colors.len() >= size.ok_or_else(bad)?.pow(3) {
                return Err(bad());
            }
            let mut rgb = [0.0; 3];
            for (i, value) in rgb.iter_mut().enumerate() {
                *value = fields[i].parse().map_err(|_| bad())?;
            }
            colors.push(rgb);
        }
    }
    Lut::new(size.ok_or_else(bad)?, colors)
}

pub fn write_cube(path: &Path, lut: &Lut, title: &str) -> Result<()> {
    Lut::new(lut.size, lut.colors.clone())?;
    let title: String = title
        .chars()
        .filter(|c| c.is_ascii_graphic() && *c != '"' || *c == ' ')
        .collect();
    let title = if title.trim().is_empty() {
        "Ekphrasis style"
    } else {
        title.trim()
    };
    let mut text = format!(
        "TITLE \"{title}\"\nLUT_3D_SIZE {}\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\n",
        lut.size
    );
    for rgb in &lut.colors {
        writeln!(text, "{:.6} {:.6} {:.6}", rgb[0], rgb[1], rgb[2]).expect("write string");
    }
    std::fs::write(path, text)?;
    Ok(())
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn map_rgb(im: &DynamicImage, mut transform: impl FnMut([f32; 3]) -> [f32; 3]) -> DynamicImage {
    let mut out = im.to_rgba8();
    for p in out.pixels_mut() {
        let rgb = transform([p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0));
        *p = Rgba([byte(rgb[0]), byte(rgb[1]), byte(rgb[2]), p[3]]);
    }
    let out = DynamicImage::ImageRgba8(out);
    if im.color().has_alpha() {
        out
    } else {
        DynamicImage::ImageRgb8(out.to_rgb8())
    }
}

pub fn apply_lut(im: &DynamicImage, lut: &Lut) -> DynamicImage {
    map_rgb(im, |rgb| lut.lookup(rgb))
}

pub fn make_chart(size: usize) -> Result<DynamicImage> {
    let lut = Lut::identity(size)?;
    let cols = (lut.colors.len() as f64).sqrt().ceil() as usize;
    let side = cols * BLOCK;
    if side > CHART as usize {
        return Err(Error::BadInput("chart is too large".into()));
    }
    let off = (CHART as usize - side) / 2;
    let mut image = RgbImage::from_pixel(CHART, CHART, Rgb([128; 3]));
    for (i, rgb) in lut.colors.iter().enumerate() {
        let (x, y) = (off + i % cols * BLOCK, off + i / cols * BLOCK);
        for yy in y..y + BLOCK {
            for xx in x..x + BLOCK {
                image.put_pixel(xx as u32, yy as u32, Rgb(rgb.map(byte)));
            }
        }
    }
    Ok(DynamicImage::ImageRgb8(image))
}

pub fn read_chart(im: &DynamicImage, size: usize) -> Result<Option<Lut>> {
    if (im.width(), im.height()) != (CHART, CHART) {
        return Ok(None);
    }
    let mut lut = Lut::identity(size)?;
    let cols = (lut.colors.len() as f64).sqrt().ceil() as usize;
    if cols * BLOCK > CHART as usize {
        return Err(Error::BadInput("chart is too large".into()));
    }
    let off = (CHART as usize - cols * BLOCK) / 2;
    let rgb = im.to_rgb8();
    for (i, color) in lut.colors.iter_mut().enumerate() {
        let (x, y) = (off + i % cols * BLOCK, off + i / cols * BLOCK);
        let mut sums = [0.0; 3];
        for yy in y + 3..y + BLOCK - 3 {
            for xx in x + 3..x + BLOCK - 3 {
                let p = rgb.get_pixel(xx as u32, yy as u32);
                for c in 0..3 {
                    sums[c] += f32::from(p[c]) / 255.0;
                }
            }
        }
        *color = sums.map(|v| v / 64.0);
    }
    Ok(Some(lut))
}

const M: [[f32; 3]; 3] = [
    [0.4124564, 0.3575761, 0.1804375],
    [0.2126729, 0.7151522, 0.072175],
    [0.0193339, 0.119192, 0.9503041],
];
const INV: [[f32; 3]; 3] = [
    [3.240_455, -1.5371389, -0.49853155],
    [-0.9692664, 1.8760109, 0.04155608],
    [0.05564342, -0.20402585, 1.0572252],
];
const WHITE: [f32; 3] = [0.95047, 1.0, 1.08883];

fn multiply(matrix: [[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

pub fn rgb_to_lab(rgb: [f32; 3]) -> [f32; 3] {
    let lin = rgb.map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let xyz = multiply(M, lin);
    let f: [f32; 3] = std::array::from_fn(|i| {
        let v = xyz[i] / WHITE[i];
        if v > 0.008856 {
            v.cbrt()
        } else {
            7.787 * v + 16.0 / 116.0
        }
    });
    [
        116.0 * f[1] - 16.0,
        500.0 * (f[0] - f[1]),
        200.0 * (f[1] - f[2]),
    ]
}

pub fn lab_to_rgb(lab: [f32; 3]) -> [f32; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let f = [fy + lab[1] / 500.0, fy, fy - lab[2] / 200.0];
    let xyz = std::array::from_fn(|i| {
        let v = f[i];
        (if v > 0.206893 {
            v.powi(3)
        } else {
            (v - 16.0 / 116.0) / 7.787
        }) * WHITE[i]
    });
    multiply(INV, xyz).map(|v| {
        let v = v.max(0.0);
        (if v <= 0.0031308 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        })
        .clamp(0.0, 1.0)
    })
}

fn stats(im: &DynamicImage) -> ([f32; 3], [f32; 3]) {
    let step =
        ((f64::from(im.width()) * f64::from(im.height()) / 250_000.0).sqrt() as usize).max(1);
    let rgb = im.to_rgba8();
    let visible = im.color().has_alpha()
        && (0..im.height()).step_by(step).any(|y| {
            (0..im.width())
                .step_by(step)
                .any(|x| rgb.get_pixel(x, y)[3] > 127)
        });
    // Welford's algorithm avoids a second image-sized Lab allocation.
    let mut count = 0.0;
    let (mut mean, mut m2) = ([0.0_f64; 3], [0.0_f64; 3]);
    for y in (0..im.height()).step_by(step) {
        for x in (0..im.width()).step_by(step) {
            let p = rgb.get_pixel(x, y);
            if visible && p[3] <= 127 {
                continue;
            }
            let lab = rgb_to_lab([p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0));
            count += 1.0;
            for c in 0..3 {
                let d = f64::from(lab[c]) - mean[c];
                mean[c] += d / count;
                m2[c] += d * (f64::from(lab[c]) - mean[c]);
            }
        }
    }
    (
        mean.map(|v| v as f32),
        m2.map(|v| (v / count.max(1.0)).sqrt() as f32 + 0.001),
    )
}

pub fn color_distance(a: &DynamicImage, b: &DynamicImage) -> f32 {
    let ((ma, sa), (mb, sb)) = (stats(a), stats(b));
    let distance: f32 = (0..3)
        .map(|i| (ma[i] - mb[i]).powi(2) + (sa[i] - sb[i]).powi(2))
        .sum();
    (distance.sqrt() * 10.0).round_ties_even() / 10.0
}

pub fn harmonize(
    im: &DynamicImage,
    reference: &DynamicImage,
    strength: f32,
) -> (DynamicImage, f32, f32) {
    let strength = strength.clamp(0.0, 1.0);
    let before = color_distance(im, reference);
    if strength == 0.0 {
        return (im.clone(), before, before);
    }
    let ((mu_s, sd_s), (mu_r, sd_r)) = (stats(im), stats(reference));
    let ratio: [f32; 3] = std::array::from_fn(|i| (sd_r[i] / sd_s[i]).clamp(0.5, 2.0));
    let out = map_rgb(im, |rgb| {
        let lab = rgb_to_lab(rgb);
        lab_to_rgb(std::array::from_fn(|i| {
            lab[i] + strength * ((lab[i] - mu_s[i]) * ratio[i] + mu_r[i] - lab[i])
        }))
    });
    let after = color_distance(&out, reference);
    (out, before, after)
}
