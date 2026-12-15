//! Declarative style recipes: the `ops` chain in `styles/<id>/style.json`.
//!
//! Codex writes the recipe, Rust executes it — no Python involved.
//!
//! ```json
//! {"version": 3, "kind": "script", "brief": "…", "summary": "…",
//!  "ops": [{"op": "adjust", "exposure": 0.2, "contrast": 15},
//!          {"op": "split_toning", "shadows": {"hue": 210, "sat": 0.2}},
//!          {"op": "vignette", "amount": -0.3},
//!          {"op": "grain", "amount": 0.05}]}
//! ```
//!
//! Auto-normalization precedes the ordered creative ops. Colour ops (`adjust`, `hsl`, `curves`, `split_toning`, `bw`, `lut`) are
//! per-pixel and can be baked into a 3D LUT; spatial ops (`vignette`, `grain`, `sharpen`,
//! `blur`) and geometry (`crop_aspect`, `crop`, `straighten`, `rotate`, `flip`, `resize`) cannot.
//!
//! The same ops drive Codex's precise one-off edits (`ekphrasis style-render`), so no
//! Python is needed anywhere.

mod grading;
mod masks;

use std::collections::BTreeMap;
use std::path::Path;

pub use grading::Shift;
pub use masks::{Mask, MaskResolver, MaskSource};
use masks::{Masks, Selector};

use ek_core::{Error, Result};
use image::{imageops, DynamicImage, ImageBuffer, Rgb32FImage};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::adjust::{adjust_pixel, luma, AdjValues};
use crate::color::{read_cube, Lut};
use crate::geometry::{fit_long_side, inscribed_rect, normalize, py_round, rotated_canvas};
use crate::ops::Ops;

/// Format version written by the compile prompt.
pub const RECIPE_VERSION: u64 = 3;

/// One op as written in JSON; validated and resolved into [`Op`] by [`Recipe::from_value`].
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum RawOp {
    Hsl {
        bands: BTreeMap<grading::Band, Shift>,
    },
    Clarity {
        amount: f32,
    },
    Dehaze {
        amount: f32,
    },
    AutoNormalize {
        #[serde(default = "one")]
        strength: f32,
    },
    Canvas {
        #[serde(default)]
        degrees: f64,
        crop: Option<crate::ops::Crop>,
    },
    Adjust {
        #[serde(default)]
        exposure: f32,
        #[serde(default)]
        contrast: f32,
        #[serde(default)]
        highlights: f32,
        #[serde(default)]
        shadows: f32,
        #[serde(default)]
        temperature: f32,
        #[serde(default)]
        tint: f32,
        #[serde(default)]
        saturation: f32,
        #[serde(default)]
        vibrance: f32,
    },
    Curves {
        rgb: Option<Vec<[f32; 2]>>,
        r: Option<Vec<[f32; 2]>>,
        g: Option<Vec<[f32; 2]>>,
        b: Option<Vec<[f32; 2]>>,
    },
    SplitToning {
        shadows: Option<Tone>,
        highlights: Option<Tone>,
        #[serde(default)]
        balance: f32,
    },
    Bw {
        mix: Option<[f32; 3]>,
        #[serde(default = "one")]
        strength: f32,
    },
    Lut {
        file: String,
        #[serde(default = "one")]
        strength: f32,
    },
    Vignette {
        amount: f32,
        #[serde(default = "vignette_radius")]
        radius: f32,
        #[serde(default = "half")]
        softness: f32,
    },
    Grain {
        amount: f32,
        #[serde(default = "grain_size")]
        size: f32,
        #[serde(default)]
        seed: u32,
    },
    Sharpen {
        amount: f32,
        #[serde(default = "one")]
        radius_px: f32,
    },
    Blur {
        radius: f32,
    },
    CropAspect {
        aspect: f32,
        #[serde(default)]
        anchor: Anchor,
    },
    Crop {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Straighten {
        degrees: f32,
    },
    Rotate {
        degrees: f32,
    },
    Flip {
        #[serde(default)]
        h: bool,
        #[serde(default)]
        v: bool,
    },
    Resize {
        max_side: u32,
    },
}

fn one() -> f32 {
    1.0
}
fn half() -> f32 {
    0.5
}
fn vignette_radius() -> f32 {
    0.75
}
fn grain_size() -> f32 {
    0.0005
}

/// Hue in degrees, strength 0..1.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tone {
    pub hue: f32,
    pub sat: f32,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    #[default]
    Center,
    Top,
    Bottom,
    Left,
    Right,
}

/// A validated op, ready to run.
#[derive(Debug, Clone)]
pub enum Op {
    Hsl([Shift; 8]),
    Clarity(f32),
    Dehaze(f32),
    AutoNormalize(f32),
    Masked(Mask, Box<Op>),
    /// Expanded rotation followed by the editor's exact-aspect frame.
    Canvas {
        degrees: f64,
        crop: Option<crate::ops::Crop>,
    },
    Adjust(AdjValues),
    /// Lookup tables for the master and per-channel curves, [`CURVE_STEPS`] entries each.
    Curves(Box<[Vec<f32>; 4]>),
    SplitToning {
        shadows: Option<Tone>,
        highlights: Option<Tone>,
        balance: f32,
    },
    Bw {
        mix: [f32; 3],
        strength: f32,
    },
    Lut {
        lut: Box<Lut>,
        strength: f32,
    },
    Vignette {
        amount: f32,
        radius: f32,
        softness: f32,
    },
    Grain {
        amount: f32,
        size: f32,
        seed: u32,
    },
    Sharpen {
        amount: f32,
        radius_px: f32,
    },
    Blur {
        radius: f32,
    },
    CropAspect {
        aspect: f32,
        anchor: Anchor,
    },
    /// Fractions of the current frame: left, top, width, height.
    Crop {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    /// Clockwise rotation by a small angle, cropped to the largest rectangle without empty corners.
    Straighten(f32),
    Rotate(u32),
    Flip {
        h: bool,
        v: bool,
    },
    Resize(u32),
}

impl Op {
    /// Per-pixel colour op: depends only on the pixel's own RGB value.
    pub fn is_color(&self) -> bool {
        matches!(
            self,
            Op::Hsl(_)
                | Op::Adjust(_)
                | Op::Curves(_)
                | Op::SplitToning { .. }
                | Op::Bw { .. }
                | Op::Lut { .. }
        )
    }

    fn supports_mask(&self) -> bool {
        self.is_color()
            || matches!(
                self,
                Self::Clarity(_) | Self::Dehaze(_) | Self::Vignette { .. }
            )
    }

    fn grade(&self, work: &mut Rgb32FImage) {
        match *self {
            Self::Clarity(amount) => grading::local_contrast(work, amount, false),
            Self::Dehaze(amount) => grading::local_contrast(work, amount, true),
            Self::Vignette {
                amount,
                radius,
                softness,
            } => vignette(work, amount, radius, softness),
            _ => work.pixels_mut().for_each(|p| {
                p.0 = self.pixel(p.0).map(|c| c.clamp(0.0, 1.0));
            }),
        }
    }

    fn pixel(&self, x: [f32; 3]) -> [f32; 3] {
        match self {
            Op::Hsl(bands) => grading::hsl(x, bands),
            Op::Adjust(a) => adjust_pixel(x, a),
            Op::Curves(tables) => {
                let y = x.map(|v| curve_lookup(&tables[0], v));
                [
                    curve_lookup(&tables[1], y[0]),
                    curve_lookup(&tables[2], y[1]),
                    curve_lookup(&tables[3], y[2]),
                ]
            }
            Op::SplitToning {
                shadows,
                highlights,
                balance,
            } => split_tone(x, *shadows, *highlights, *balance),
            Op::Bw { mix, strength } => {
                let g = (x[0] * mix[0] + x[1] * mix[1] + x[2] * mix[2]).clamp(0.0, 1.0);
                x.map(|c| c + (g - c) * strength)
            }
            Op::Lut { lut, strength } => {
                let y = lut.lookup(x);
                std::array::from_fn(|i| x[i] + (y[i] - x[i]) * strength)
            }
            _ => x,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Recipe {
    pub ops: Vec<Op>,
    source: Vec<Value>,
}

fn bad(message: impl std::fmt::Display) -> Error {
    Error::BadInput(format!("style recipe: {message}"))
}

fn finite(name: &str, v: f32) -> Result<f32> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(bad(format!("{name} is not a number")))
    }
}

impl Recipe {
    /// Read `style.json` and resolve `ops`; `.cube` files are looked up next to it.
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path)?;
        let value: Value = serde_json::from_slice(&raw).map_err(bad)?;
        let dir = path.parent().unwrap_or(Path::new("."));
        Self::from_value(&value, dir)
    }

    /// `true` when `style.json` has an `ops` array (a declarative recipe, not a legacy `style.py` spec).
    pub fn has_ops(spec: &Value) -> bool {
        spec.get("ops").is_some_and(Value::is_array)
    }

    pub fn from_value(spec: &Value, dir: &Path) -> Result<Self> {
        let raw = spec
            .get("ops")
            .ok_or_else(|| bad("missing \"ops\""))?
            .as_array()
            .ok_or_else(|| bad("\"ops\" must be an array"))?;
        if raw.is_empty() {
            return Err(bad("\"ops\" is empty"));
        }
        if raw.len() > 64 {
            return Err(bad("too many ops"));
        }
        let mut ops = Vec::with_capacity(raw.len());
        let mut source = raw.clone();
        let mut normalize = None;
        for (i, v) in raw.iter().enumerate() {
            let op = parse_op(v.clone(), dir).map_err(|e| bad(format!("op #{}: {e}", i + 1)))?;
            if matches!(op, Op::AutoNormalize(_)) && normalize.replace(i).is_some() {
                return Err(bad("use auto_normalize at most once"));
            }
            ops.push(op);
        }
        // Normalize the original once, even if a client appended it to an existing grade.
        if let Some(i) = normalize {
            ops[..=i].rotate_right(1);
            source[..=i].rotate_right(1);
        }
        Ok(Self { ops, source })
    }

    /// Compact editable inputs, without derived curve tables, masks or baked LUTs.
    pub fn snapshot(&self) -> Value {
        json!({"version": RECIPE_VERSION, "ops": &self.source})
    }

    /// `true` when every op is a per-pixel colour op, so a LUT reproduces the recipe exactly.
    pub fn is_color_only(&self) -> bool {
        self.ops.iter().all(Op::is_color)
    }

    /// Run only the colour ops on one pixel (used to bake LUTs).
    pub fn color_pixel(&self, mut x: [f32; 3]) -> [f32; 3] {
        for op in self.ops.iter().filter(|o| o.is_color()) {
            x = op.pixel(x).map(|c| c.clamp(0.0, 1.0));
        }
        x
    }

    /// Bake the colour ops into a `size³` LUT; spatial and geometry ops are skipped.
    pub fn bake_lut(&self, size: usize) -> Result<Lut> {
        let identity = Lut::identity(size)?;
        Lut::new(
            size,
            identity
                .colors
                .iter()
                .map(|c| self.color_pixel(*c))
                .collect(),
        )
    }

    /// Run the whole recipe. Alpha is preserved; output is 8-bit RGB or RGBA.
    pub fn apply(&self, im: &DynamicImage) -> Result<DynamicImage> {
        self.apply_with_masks(im, &|_, _| {
            Err(bad("mask requires a segmentation provider"))
        })
    }

    /// Resolve masks lazily at the current geometry. Model errors are propagated.
    pub fn apply_with_masks(
        &self,
        im: &DynamicImage,
        resolve_mask: &MaskResolver<'_>,
    ) -> Result<DynamicImage> {
        let (mut work, mut alpha) = split(normalize(im.clone()));
        let mut masks = Masks::default();
        for op in &self.ops {
            if op.supports_mask() {
                op.grade(&mut work);
                continue;
            }
            match *op {
                Op::AutoNormalize(strength) => {
                    Op::Adjust(grading::normalization(im, strength)).grade(&mut work);
                }
                Op::Masked(mask, ref inner) => {
                    let Some(weights) =
                        masks.resolve(mask, || assemble(&work, alpha.as_ref()), resolve_mask)?
                    else {
                        continue;
                    };
                    let mut edited = work.clone();
                    inner.grade(&mut edited);
                    for ((p, q), weight) in
                        work.pixels_mut().zip(edited.pixels()).zip(weights.pixels())
                    {
                        let t = f32::from(weight[0]) / 255.0;
                        for c in 0..3 {
                            p[c] += t * (q[c] - p[c]);
                        }
                    }
                }
                Op::Canvas { degrees, crop } => {
                    let ops = Ops {
                        rotate: degrees,
                        crop,
                        ..Ops::default()
                    };
                    (work, alpha) = split(crate::geometry::geometry(
                        &assemble(&work, alpha.as_ref()),
                        &ops,
                    ));
                    masks = Masks::default();
                }
                Op::Grain { amount, size, seed } => grain(&mut work, amount, size, seed),
                Op::Sharpen { amount, radius_px } => {
                    let blurred = imageops::blur(&work, radius_px);
                    for (p, b) in work.pixels_mut().zip(blurred.pixels()) {
                        for c in 0..3 {
                            p[c] = (p[c] + (p[c] - b[c]) * amount).clamp(0.0, 1.0);
                        }
                    }
                }
                Op::Blur { radius } => {
                    let sigma = radius * work.width().max(work.height()) as f32;
                    if sigma >= 0.3 {
                        work = imageops::blur(&work, sigma);
                    }
                }
                Op::CropAspect { aspect, anchor } => {
                    masks = Masks::default();
                    let (x, y, w, h) = aspect_rect(work.width(), work.height(), aspect, anchor);
                    work = imageops::crop_imm(&work, x, y, w, h).to_image();
                    alpha = alpha.map(|a| imageops::crop_imm(&a, x, y, w, h).to_image());
                }
                Op::Rotate(deg) => {
                    masks = Masks::default();
                    let (r, a) = match deg {
                        90 => (
                            imageops::rotate90(&work),
                            alpha.as_ref().map(imageops::rotate90),
                        ),
                        180 => (
                            imageops::rotate180(&work),
                            alpha.as_ref().map(imageops::rotate180),
                        ),
                        _ => (
                            imageops::rotate270(&work),
                            alpha.as_ref().map(imageops::rotate270),
                        ),
                    };
                    work = r;
                    alpha = a;
                }
                Op::Flip { h, v } => {
                    masks = Masks::default();
                    if h {
                        imageops::flip_horizontal_in_place(&mut work);
                        if let Some(a) = alpha.as_mut() {
                            imageops::flip_horizontal_in_place(a);
                        }
                    }
                    if v {
                        imageops::flip_vertical_in_place(&mut work);
                        if let Some(a) = alpha.as_mut() {
                            imageops::flip_vertical_in_place(a);
                        }
                    }
                }
                Op::Crop { x, y, w, h } => {
                    masks = Masks::default();
                    let (fw, fh) = (work.width() as f32, work.height() as f32);
                    let x0 = ((x * fw).round() as u32).min(work.width() - 1);
                    let y0 = ((y * fh).round() as u32).min(work.height() - 1);
                    let cw = ((w * fw).round() as u32).clamp(1, work.width() - x0);
                    let ch = ((h * fh).round() as u32).clamp(1, work.height() - y0);
                    work = imageops::crop_imm(&work, x0, y0, cw, ch).to_image();
                    alpha = alpha.map(|a| imageops::crop_imm(&a, x0, y0, cw, ch).to_image());
                }
                Op::Straighten(degrees) => {
                    masks = Masks::default();
                    // Same resampling as the manual straighten slider, then trim the empty corners.
                    let (w, h) = (f64::from(work.width()), f64::from(work.height()));
                    let ops = Ops {
                        rotate: f64::from(degrees).rem_euclid(360.0),
                        ..Ops::default()
                    };
                    let canvas = rotated_canvas(&assemble(&work, alpha.as_ref()), &ops);
                    let (iw, ih) = inscribed_rect(w, h, f64::from(degrees));
                    let (cw, ch) = (
                        (iw.floor() as u32).clamp(1, canvas.width()),
                        (ih.floor() as u32).clamp(1, canvas.height()),
                    );
                    let x0 = (canvas.width() - cw) / 2;
                    let y0 = (canvas.height() - ch) / 2;
                    (work, alpha) = split(canvas.crop_imm(x0, y0, cw, ch));
                }
                Op::Resize(side) => {
                    masks = Masks::default();
                    // Resize through the Pillow-compatible 8-bit path, like manual tools.
                    let current = assemble(&work, alpha.as_ref());
                    (work, alpha) = split(fit_long_side(current, side));
                }
                _ => unreachable!("colour ops handled above"),
            }
        }
        Ok(assemble(&work, alpha.as_ref()))
    }
}

/// Back to the float working image plus an optional alpha plane.
fn split(im: DynamicImage) -> (Rgb32FImage, Option<image::GrayImage>) {
    let alpha = match &im {
        DynamicImage::ImageRgba8(rgba) => {
            Some(ImageBuffer::from_fn(rgba.width(), rgba.height(), |x, y| {
                image::Luma([rgba.get_pixel(x, y)[3]])
            }))
        }
        _ => None,
    };
    (im.to_rgb32f(), alpha)
}

fn assemble(work: &Rgb32FImage, alpha: Option<&image::GrayImage>) -> DynamicImage {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    match alpha {
        Some(a) => {
            DynamicImage::ImageRgba8(ImageBuffer::from_fn(work.width(), work.height(), |x, y| {
                let p = work.get_pixel(x, y);
                image::Rgba([byte(p[0]), byte(p[1]), byte(p[2]), a.get_pixel(x, y)[0]])
            }))
        }
        None => {
            DynamicImage::ImageRgb8(ImageBuffer::from_fn(work.width(), work.height(), |x, y| {
                image::Rgb(work.get_pixel(x, y).0.map(byte))
            }))
        }
    }
}

fn parse_op(mut raw: Value, dir: &Path) -> Result<Op> {
    let mask = raw
        .as_object_mut()
        .and_then(|obj| obj.remove("mask"))
        .map(serde_json::from_value::<Selector>)
        .transpose()
        .map_err(bad)?;
    let op = resolve(serde_json::from_value(raw).map_err(bad)?, dir)?;
    match mask {
        Some(m) if op.supports_mask() => Ok(Op::Masked(m.resolve()?, Box::new(op))),
        Some(_) => Err(bad("mask requires a color or light operation")),
        None => Ok(op),
    }
}

fn resolve(op: RawOp, dir: &Path) -> Result<Op> {
    Ok(match op {
        RawOp::Hsl { bands } => Op::Hsl(grading::mixer(bands)?),
        RawOp::Clarity { amount } => Op::Clarity(finite("amount", amount)?.clamp(-1.0, 1.0)),
        RawOp::Dehaze { amount } => Op::Dehaze(finite("amount", amount)?.clamp(-1.0, 1.0)),
        RawOp::AutoNormalize { strength } => {
            Op::AutoNormalize(finite("strength", strength)?.clamp(0.0, 1.0))
        }
        RawOp::Canvas { degrees, crop } => {
            if let Some(c) = crop {
                if c.x < 0.0
                    || c.y < 0.0
                    || c.w <= 0.001
                    || c.h <= 0.001
                    || c.x + c.w > 1.000001
                    || c.y + c.h > 1.000001
                    || c.aspect.is_some_and(|a| !(0.05..=20.).contains(&a))
                {
                    return Err(bad("invalid canvas crop"));
                }
            }
            Op::Canvas {
                degrees: degrees.rem_euclid(360.0),
                crop,
            }
        }
        RawOp::Adjust {
            exposure,
            contrast,
            highlights,
            shadows,
            temperature,
            tint,
            saturation,
            vibrance,
        } => {
            let pct = |name, v| finite(name, v).map(|v: f32| v.clamp(-100.0, 100.0));
            Op::Adjust(AdjValues {
                exposure: finite("exposure", exposure)?.clamp(-2.0, 2.0),
                contrast: pct("contrast", contrast)?,
                highlights: pct("highlights", highlights)?,
                shadows: pct("shadows", shadows)?,
                temperature: pct("temperature", temperature)?,
                tint: pct("tint", tint)?,
                saturation: pct("saturation", saturation)?,
                vibrance: pct("vibrance", vibrance)?,
            })
        }
        RawOp::Curves { rgb, r, g, b } => {
            if rgb.is_none() && r.is_none() && g.is_none() && b.is_none() {
                return Err(bad("curves need at least one of rgb/r/g/b"));
            }
            let table = |points: Option<Vec<[f32; 2]>>| -> Result<Vec<f32>> {
                points.map_or_else(|| Ok(identity_curve()), |p| curve_table(&p))
            };
            Op::Curves(Box::new([table(rgb)?, table(r)?, table(g)?, table(b)?]))
        }
        RawOp::SplitToning {
            shadows,
            highlights,
            balance,
        } => {
            let check = |t: Option<Tone>| -> Result<Option<Tone>> {
                t.map(|t| {
                    Ok(Tone {
                        hue: finite("hue", t.hue)?.rem_euclid(360.0),
                        sat: finite("sat", t.sat)?.clamp(0.0, 1.0),
                    })
                })
                .transpose()
            };
            Op::SplitToning {
                shadows: check(shadows)?,
                highlights: check(highlights)?,
                balance: finite("balance", balance)?.clamp(-1.0, 1.0),
            }
        }
        RawOp::Bw { mix, strength } => {
            let mix = mix.unwrap_or([0.2126, 0.7152, 0.0722]);
            for v in mix {
                finite("mix", v)?;
            }
            let sum: f32 = mix.iter().sum();
            if sum.abs() < 1e-3 {
                return Err(bad("bw mix must not sum to zero"));
            }
            Op::Bw {
                mix: mix.map(|v| v / sum),
                strength: finite("strength", strength)?.clamp(0.0, 1.0),
            }
        }
        RawOp::Lut { file, strength } => {
            let name = Path::new(&file);
            let plain = name.components().count() == 1
                && name
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("cube"))
                && !file.starts_with('.');
            if !plain {
                return Err(bad(format!(
                    "lut file must be a .cube file name in the style folder: {file:?}"
                )));
            }
            if file == "style.cube" {
                return Err(bad("style.cube is reserved for the baked LUT"));
            }
            Op::Lut {
                lut: Box::new(read_cube(&dir.join(name))?),
                strength: finite("strength", strength)?.clamp(0.0, 1.0),
            }
        }
        RawOp::Vignette {
            amount,
            radius,
            softness,
        } => Op::Vignette {
            amount: finite("amount", amount)?.clamp(-1.0, 1.0),
            radius: finite("radius", radius)?.clamp(0.0, 1.5),
            softness: finite("softness", softness)?.clamp(0.01, 1.0),
        },
        RawOp::Grain { amount, size, seed } => Op::Grain {
            amount: finite("amount", amount)?.clamp(0.0, 1.0),
            size: finite("size", size)?.clamp(0.0001, 0.01),
            seed,
        },
        RawOp::Sharpen { amount, radius_px } => Op::Sharpen {
            amount: finite("amount", amount)?.clamp(0.0, 5.0),
            radius_px: finite("radius_px", radius_px)?.clamp(0.3, 10.0),
        },
        RawOp::Blur { radius } => Op::Blur {
            radius: finite("radius", radius)?.clamp(0.0, 0.05),
        },
        RawOp::CropAspect { aspect, anchor } => {
            let aspect = finite("aspect", aspect)?;
            if aspect <= 0.0 {
                return Err(bad("aspect must be positive (width / height)"));
            }
            Op::CropAspect {
                aspect: aspect.clamp(0.05, 20.0),
                anchor,
            }
        }
        RawOp::Crop { x, y, w, h } => {
            let x = finite("x", x)?.clamp(0.0, 1.0);
            let y = finite("y", y)?.clamp(0.0, 1.0);
            let w = finite("w", w)?.min(1.0 - x);
            let h = finite("h", h)?.min(1.0 - y);
            if w <= 0.001 || h <= 0.001 {
                return Err(bad(
                    "crop must keep a non-empty area (x, y, w, h are fractions 0..1)",
                ));
            }
            Op::Crop { x, y, w, h }
        }
        RawOp::Straighten { degrees } => {
            let d = finite("degrees", degrees)?;
            if d.abs() > 45.0 {
                return Err(bad(
                    "straighten supports -45..45 degrees; use rotate for 90° turns",
                ));
            }
            if d.abs() < 1e-3 {
                Op::Flip { h: false, v: false }
            } else {
                Op::Straighten(d)
            }
        }
        RawOp::Rotate { degrees } => {
            let d = finite("degrees", degrees)?.rem_euclid(360.0);
            let q = d / 90.0;
            if (q - q.round()).abs() > 1e-3 {
                return Err(bad("rotate supports only multiples of 90 degrees"));
            }
            match (q.round() as u32) % 4 {
                0 => Op::Flip { h: false, v: false },
                n => Op::Rotate(n * 90),
            }
        }
        RawOp::Flip { h, v } => Op::Flip { h, v },
        RawOp::Resize { max_side } => Op::Resize(max_side.clamp(16, 20000)),
    })
}

pub const CURVE_STEPS: usize = 1024;

fn identity_curve() -> Vec<f32> {
    (0..CURVE_STEPS)
        .map(|i| i as f32 / (CURVE_STEPS - 1) as f32)
        .collect()
}

/// Monotone cubic (Fritsch–Carlson) curve through the points, sampled into a table.
fn curve_table(points: &[[f32; 2]]) -> Result<Vec<f32>> {
    if points.len() < 2 || points.len() > 32 {
        return Err(bad("a curve needs 2..32 points"));
    }
    let mut p: Vec<[f32; 2]> = points
        .iter()
        .map(|&[x, y]| -> Result<[f32; 2]> {
            Ok([
                finite("curve x", x)?.clamp(0.0, 1.0),
                finite("curve y", y)?.clamp(0.0, 1.0),
            ])
        })
        .collect::<Result<_>>()?;
    p.sort_by(|a, b| a[0].total_cmp(&b[0]));
    p.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4);
    if p.len() < 2 {
        return Err(bad("curve points must have distinct x"));
    }
    let n = p.len();
    let d: Vec<f32> = p
        .windows(2)
        .map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0]))
        .collect();
    let mut m = vec![0.0f32; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for i in 1..n - 1 {
        m[i] = if d[i - 1] * d[i] <= 0.0 {
            0.0
        } else {
            (d[i - 1] + d[i]) / 2.0
        };
    }
    for i in 0..n - 1 {
        if d[i] == 0.0 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
            continue;
        }
        let (a, b) = (m[i] / d[i], m[i + 1] / d[i]);
        let s = a * a + b * b;
        if s > 9.0 {
            let t = 3.0 / s.sqrt();
            m[i] = t * a * d[i];
            m[i + 1] = t * b * d[i];
        }
    }
    Ok((0..CURVE_STEPS)
        .map(|i| {
            let x = i as f32 / (CURVE_STEPS - 1) as f32;
            if x <= p[0][0] {
                return p[0][1];
            }
            if x >= p[n - 1][0] {
                return p[n - 1][1];
            }
            let k = p
                .partition_point(|q| q[0] <= x)
                .saturating_sub(1)
                .min(n - 2);
            let h = p[k + 1][0] - p[k][0];
            let t = (x - p[k][0]) / h;
            let (t2, t3) = (t * t, t * t * t);
            let y = (2.0 * t3 - 3.0 * t2 + 1.0) * p[k][1]
                + (t3 - 2.0 * t2 + t) * h * m[k]
                + (-2.0 * t3 + 3.0 * t2) * p[k + 1][1]
                + (t3 - t2) * h * m[k + 1];
            y.clamp(0.0, 1.0)
        })
        .collect())
}

fn curve_lookup(table: &[f32], v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0) * (table.len() - 1) as f32;
    let i = (x as usize).min(table.len() - 2);
    let f = x - i as f32;
    table[i] * (1.0 - f) + table[i + 1] * f
}

/// Fully saturated colour for a hue in degrees.
fn hue_rgb(hue: f32) -> [f32; 3] {
    let h = hue.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    match h as u32 {
        0 => [1.0, x, 0.0],
        1 => [x, 1.0, 0.0],
        2 => [0.0, 1.0, x],
        3 => [0.0, x, 1.0],
        4 => [x, 0.0, 1.0],
        _ => [1.0, 0.0, x],
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Tint shadows and highlights, keeping luminance; `balance` > 0 favours highlights.
fn split_tone(
    x: [f32; 3],
    shadows: Option<Tone>,
    highlights: Option<Tone>,
    balance: f32,
) -> [f32; 3] {
    let l = luma(x).clamp(0.0, 1.0);
    let pivot = 0.5 - balance * 0.35;
    let mut out = x;
    let mut add = |tone: Option<Tone>, weight: f32| {
        if let Some(t) = tone {
            let c = hue_rgb(t.hue);
            let cl = luma(c);
            let w = weight * t.sat * 0.5;
            for i in 0..3 {
                out[i] += (c[i] - cl) * w;
            }
        }
    };
    add(shadows, 1.0 - smoothstep(0.0, pivot * 2.0, l));
    add(highlights, smoothstep(pivot * 2.0 - 1.0, 1.0, l));
    out
}

/// Darken (`amount` < 0) or lighten the corners; distances are relative (corner = 1).
fn vignette(work: &mut Rgb32FImage, amount: f32, radius: f32, softness: f32) {
    if amount == 0.0 {
        return;
    }
    let (w, h) = (work.width() as f32, work.height() as f32);
    for (x, y, p) in work.enumerate_pixels_mut() {
        let dx = (x as f32 + 0.5) / w * 2.0 - 1.0;
        let dy = (y as f32 + 0.5) / h * 2.0 - 1.0;
        let d = ((dx * dx + dy * dy) / 2.0).sqrt();
        let t = smoothstep(radius - softness / 2.0, radius + softness / 2.0, d);
        for c in 0..3 {
            p[c] = if amount < 0.0 {
                p[c] * (1.0 + amount * t)
            } else {
                p[c] + (1.0 - p[c]) * amount * t
            }
            .clamp(0.0, 1.0);
        }
    }
}

fn hash(x: i64, y: i64, seed: u32) -> f32 {
    let mut h = (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ u64::from(seed).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    (h >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
}

/// Deterministic monochrome film grain; `size` is the grain cell relative to the long side.
fn grain(work: &mut Rgb32FImage, amount: f32, size: f32, seed: u32) {
    if amount == 0.0 {
        return;
    }
    let cell = (size * work.width().max(work.height()) as f32).max(1.0);
    for (x, y, p) in work.enumerate_pixels_mut() {
        let (fx, fy) = (x as f32 / cell, y as f32 / cell);
        let (ix, iy) = (fx.floor() as i64, fy.floor() as i64);
        let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
        let top = hash(ix, iy, seed) * (1.0 - tx) + hash(ix + 1, iy, seed) * tx;
        let bottom = hash(ix, iy + 1, seed) * (1.0 - tx) + hash(ix + 1, iy + 1, seed) * tx;
        let n = top * (1.0 - ty) + bottom * ty;
        let l = luma(p.0).clamp(0.0, 1.0);
        // Strongest in midtones, like film.
        let k = n * amount * 0.5 * (0.35 + 2.6 * l * (1.0 - l));
        for c in 0..3 {
            p[c] = (p[c] + k).clamp(0.0, 1.0);
        }
    }
}

/// Largest `aspect` (w/h) rectangle inside `w×h`, placed by `anchor`.
fn aspect_rect(w: u32, h: u32, aspect: f32, anchor: Anchor) -> (u32, u32, u32, u32) {
    let (fw, fh) = (f64::from(w), f64::from(h));
    let aspect = f64::from(aspect);
    let (cw, ch) = if fw / fh > aspect {
        (py_round(fh * aspect).clamp(1.0, fw), fh)
    } else {
        (fw, py_round(fw / aspect).clamp(1.0, fh))
    };
    let (cw, ch) = (cw as u32, ch as u32);
    let (sx, sy) = (w - cw, h - ch);
    let (x, y) = match anchor {
        Anchor::Center => (sx / 2, sy / 2),
        Anchor::Top => (sx / 2, 0),
        Anchor::Bottom => (sx / 2, sy),
        Anchor::Left => (0, sy / 2),
        Anchor::Right => (sx, sy / 2),
    };
    (x, y, cw, ch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};
    use serde_json::json;

    fn recipe(ops: Value) -> Result<Recipe> {
        Recipe::from_value(&json!({ "ops": ops }), Path::new("."))
    }

    fn gradient(w: u32, h: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
            Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 120])
        }))
    }

    #[test]
    fn rejects_unknown_ops_fields_and_bad_values() {
        assert!(recipe(json!([{"op": "posterize"}])).is_err());
        assert!(recipe(json!([{"op": "adjust", "glow": 3}])).is_err());
        assert!(recipe(json!([])).is_err());
        assert!(recipe(json!([{"op": "rotate", "degrees": 12}])).is_err());
        assert!(recipe(json!([{"op": "curves"}])).is_err());
        assert!(recipe(json!([{"op": "crop_aspect", "aspect": 0}])).is_err());
        assert!(recipe(json!([{"op": "crop", "x": 0.5, "y": 0, "w": 0, "h": 1}])).is_err());
        assert!(recipe(json!([{"op": "crop", "x": 0, "y": 0, "w": 1}])).is_err());
        assert!(recipe(json!([{"op": "straighten", "degrees": 60}])).is_err());
        assert!(recipe(json!([{"op": "lut", "file": "../x.cube"}])).is_err());
        assert!(recipe(json!([{"op": "lut", "file": "style.cube"}])).is_err());
        assert!(Recipe::from_value(&json!({"kind": "script"}), Path::new(".")).is_err());
        let err = recipe(json!([{"op": "adjust"}, {"op": "nope"}])).unwrap_err();
        assert!(err.to_string().contains("op #2"), "{err}");
    }

    #[test]
    fn adjust_matches_manual_sliders() {
        let im = gradient(32, 16);
        let r =
            recipe(json!([{"op": "adjust", "exposure": 0.4, "contrast": 20, "temperature": 30}]))
                .unwrap();
        let manual = crate::adjust::adjust_image(
            im.clone(),
            &crate::ops::Adj::from_pairs(&[
                ("exposure", 0.4),
                ("contrast", 20.0),
                ("temperature", 30.0),
            ]),
        );
        assert_eq!(r.apply(&im).unwrap().to_rgb8(), manual.to_rgb8());
        assert!(r.is_color_only());
    }

    #[test]
    fn curves_are_monotone_and_hit_points() {
        let t = curve_table(&[[0.0, 0.1], [0.5, 0.6], [1.0, 0.9]]).unwrap();
        assert!((curve_lookup(&t, 0.0) - 0.1).abs() < 1e-4);
        assert!((curve_lookup(&t, 0.5) - 0.6).abs() < 1e-3);
        assert!((curve_lookup(&t, 1.0) - 0.9).abs() < 1e-4);
        assert!(t.windows(2).all(|w| w[1] >= w[0] - 1e-6));
        let id = recipe(json!([{"op": "curves", "rgb": [[0, 0], [1, 1]]}])).unwrap();
        let px = [0.2, 0.5, 0.9];
        let out = id.color_pixel(px);
        assert!(px.iter().zip(out).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    #[test]
    fn bw_and_split_toning() {
        let r = recipe(json!([{"op": "bw"}])).unwrap();
        let out = r.color_pixel([0.9, 0.2, 0.1]);
        assert!((out[0] - out[1]).abs() < 1e-6 && (out[1] - out[2]).abs() < 1e-6);
        let r = recipe(json!([{"op": "split_toning",
            "shadows": {"hue": 220, "sat": 0.6}, "highlights": {"hue": 40, "sat": 0.6}}]))
        .unwrap();
        let dark = r.color_pixel([0.15, 0.15, 0.15]);
        let light = r.color_pixel([0.85, 0.85, 0.85]);
        assert!(dark[2] > dark[0], "{dark:?}");
        assert!(light[0] > light[2], "{light:?}");
    }

    #[test]
    fn lut_op_reads_cube_next_to_recipe() {
        let dir = tempfile::tempdir().unwrap();
        let mut lut = Lut::identity(5).unwrap();
        lut.colors.iter_mut().for_each(|c| c[0] = 1.0 - c[0]);
        crate::color::write_cube(&dir.path().join("film.cube"), &lut, "t").unwrap();
        std::fs::write(
            dir.path().join("style.json"),
            json!({"ops": [{"op": "lut", "file": "film.cube", "strength": 0.5}]}).to_string(),
        )
        .unwrap();
        let r = Recipe::load(&dir.path().join("style.json")).unwrap();
        assert!((r.color_pixel([1.0, 0.5, 0.5])[0] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn baked_lut_reproduces_color_only_recipe() {
        let r = recipe(json!([
            {"op": "adjust", "contrast": 25, "saturation": -30},
            {"op": "curves", "rgb": [[0, 0.05], [0.5, 0.45], [1, 0.95]]},
            {"op": "split_toning", "shadows": {"hue": 200, "sat": 0.3}}
        ]))
        .unwrap();
        let im = gradient(64, 64);
        let lut = r.bake_lut(33).unwrap();
        let a = r.apply(&im).unwrap().to_rgb8();
        let b = crate::color::apply_lut(&im, &lut).to_rgb8();
        let max = a
            .as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        assert!(max <= 4, "max diff {max}");
    }

    #[test]
    fn spatial_ops_are_deterministic_and_keep_size_and_alpha() {
        let r = recipe(json!([
            {"op": "vignette", "amount": -0.5},
            {"op": "grain", "amount": 0.2, "seed": 3},
            {"op": "sharpen", "amount": 0.5},
            {"op": "blur", "radius": 0.01}
        ]))
        .unwrap();
        assert!(!r.is_color_only());
        let im = DynamicImage::ImageRgba8(RgbaImage::from_fn(40, 30, |x, _| {
            Rgba([128, 128, 128, (x * 6) as u8])
        }));
        let a = r.apply(&im).unwrap();
        assert_eq!(a, r.apply(&im).unwrap());
        let rgba = a.as_rgba8().expect("alpha kept");
        assert_eq!((rgba.width(), rgba.height()), (40, 30));
        assert_eq!(rgba.get_pixel(10, 5)[3], 60);
        // Vignette darkens corners more than the centre.
        let plain = recipe(json!([{"op": "vignette", "amount": -0.8}]))
            .unwrap()
            .apply(&gradient(40, 40).grayscale())
            .unwrap();
        let g = plain.to_luma8();
        assert!(g.get_pixel(0, 0)[0] < 10);
    }

    #[test]
    fn geometry_ops() {
        let im = gradient(400, 200);
        let r = recipe(json!([{"op": "crop_aspect", "aspect": 1.0, "anchor": "left"}])).unwrap();
        let out = r.apply(&im).unwrap().to_rgb8();
        assert_eq!(out.dimensions(), (200, 200));
        assert_eq!(out.get_pixel(0, 0), im.to_rgb8().get_pixel(0, 0));
        let r = recipe(json!([
            {"op": "rotate", "degrees": -90},
            {"op": "flip", "h": true},
            {"op": "resize", "max_side": 100}
        ]))
        .unwrap();
        assert_eq!(r.apply(&im).unwrap().to_rgb8().dimensions(), (50, 100));
        assert!(!recipe(json!([{"op": "rotate", "degrees": 360}]))
            .unwrap()
            .ops[0]
            .is_color());
    }

    #[test]
    fn crop_takes_fractions_of_the_frame() {
        let r = recipe(json!([{"op": "crop", "x": 0.25, "y": 0.5, "w": 0.5, "h": 0.5}])).unwrap();
        let src = gradient(200, 100);
        let out = r.apply(&src).unwrap();
        assert_eq!((out.width(), out.height()), (100, 50));
        assert_eq!(
            out.to_rgb8().get_pixel(0, 0),
            src.to_rgb8().get_pixel(50, 50)
        );
    }

    #[test]
    fn straighten_trims_empty_corners_and_keeps_alpha() {
        let r = recipe(json!([{"op": "straighten", "degrees": 5}])).unwrap();
        let src =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(300, 200, Rgba([200, 100, 50, 255])));
        let out = r.apply(&src).unwrap();
        let (iw, ih) = inscribed_rect(300.0, 200.0, 5.0);
        assert_eq!(
            (out.width(), out.height()),
            (iw.floor() as u32, ih.floor() as u32)
        );
        assert!(out.width() < 300 && out.height() < 200);
        let rgba = out.to_rgba8();
        for (x, y) in [
            (0, 0),
            (out.width() - 1, 0),
            (0, out.height() - 1),
            (out.width() - 1, out.height() - 1),
        ] {
            assert_eq!(rgba.get_pixel(x, y)[3], 255, "corner ({x},{y}) is empty");
        }
        assert!(
            recipe(json!([{"op": "straighten", "degrees": 0}]))
                .unwrap()
                .apply(&src)
                .unwrap()
                .width()
                == 300
        );
    }
}
