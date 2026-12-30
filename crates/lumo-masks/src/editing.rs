use crate::morphology::{crop_box, dilate, label_components, protect};
use crate::runtime::{Log, Segmenter, TensorData};
use crate::segment::subject_mask;
use image::{DynamicImage, GrayImage, Luma, RgbImage, Rgba, RgbaImage};
use lumo_codex::runner::{CodexRunner, Log as CodexLog, Request, Role, Task};
use lumo_core::{Error, Result};
use lumo_imaging::geometry::py_round;
use lumo_imaging::resample::{resize_gray, resize_rgb, Filter};
use tokio_util::sync::CancellationToken;

pub fn read_mask(bytes: &[u8], size: (u32, u32)) -> Result<GrayImage> {
    let im = lumo_core::upload::decode_oriented(
        std::io::Cursor::new(bytes),
        lumo_core::upload::MAX_PIXELS,
    )
    .ok_or_else(|| Error::BadInput("invalid mask image".into()))?;
    let mask = if im.color().has_alpha() {
        let rgba = im.to_rgba8();
        GrayImage::from_fn(im.width(), im.height(), |x, y| {
            Luma([rgba.get_pixel(x, y)[3]])
        })
    } else {
        im.to_luma8()
    };
    Ok(resize_gray(&mask, size.0, size.1, Filter::Bilinear))
}

pub fn coverage(mask: &GrayImage) -> f64 {
    mask.as_raw()
        .iter()
        .map(|p| f64::from(*p) / 255.0)
        .sum::<f64>()
        / (f64::from(mask.width()) * f64::from(mask.height())).max(1.0)
}

fn check_mask(im: &DynamicImage, mask: &GrayImage, keep: Option<&GrayImage>) -> Result<()> {
    if (im.width(), im.height()) != mask.dimensions()
        || keep.is_some_and(|k| k.dimensions() != mask.dimensions())
    {
        return Err(Error::BadInput("mask dimensions differ".into()));
    }
    if coverage(mask) < 0.0001 {
        return Err(Error::BadInput(
            "Маска пустая — закрасьте, что убрать".into(),
        ));
    }
    Ok(())
}

fn preserve_alpha(rgb: RgbImage, original: &DynamicImage) -> DynamicImage {
    if original.color().has_alpha() {
        let alpha = original.to_rgba8();
        DynamicImage::ImageRgba8(RgbaImage::from_fn(rgb.width(), rgb.height(), |x, y| {
            let p = rgb.get_pixel(x, y);
            Rgba([p[0], p[1], p[2], alpha.get_pixel(x, y)[3]])
        }))
    } else {
        DynamicImage::ImageRgb8(rgb)
    }
}

fn blend_fill(
    out: &mut RgbImage,
    fill: &RgbImage,
    soft: &GrayImage,
    mask: &GrayImage,
    keep: Option<&GrayImage>,
    left: u32,
    top: u32,
) {
    for (x, y, p) in fill.enumerate_pixels() {
        let (xx, yy) = (left + x, top + y);
        // Feather inside the user's mask; protected and unselected pixels stay exact.
        let a = if keep.is_some_and(|k| k.get_pixel(xx, yy)[0] > 127) {
            0
        } else {
            u32::from(soft.get_pixel(x, y)[0]) * u32::from(mask.get_pixel(xx, yy)[0]) / 255
        };
        let dst = out.get_pixel_mut(xx, yy);
        for c in 0..3 {
            dst[c] = ((u32::from(p[c]) * a + u32::from(dst[c]) * (255 - a) + 127) / 255) as u8;
        }
    }
}

pub fn lama_fill(
    engine: &dyn Segmenter,
    im: &DynamicImage,
    mask: &GrayImage,
    keep: Option<&GrayImage>,
    log: Log<'_>,
) -> Result<DynamicImage> {
    check_mask(im, mask, keep)?;
    let (w, h) = (im.width(), im.height());
    let grow = (py_round(f64::from(w.max(h)) * 0.006) as u32).max(3);
    let binary = GrayImage::from_fn(w, h, |x, y| {
        Luma([if mask.get_pixel(x, y)[0] > 127 {
            255
        } else {
            0
        }])
    });
    let m = protect(&dilate(&binary, grow), keep)?;
    let (labels, components) = label_components(&m, 256, 0.00002)?;
    let mut out = im.to_rgb8();
    for (i, c) in components.iter().enumerate() {
        let [x, y, bw, bh] = c.bbox;
        let (left, top, right, bottom) = crop_box(
            [
                x * f64::from(w),
                y * f64::from(h),
                (x + bw) * f64::from(w),
                (y + bh) * f64::from(h),
            ],
            w,
            h,
            512.min(w).min(h),
            &[1.0],
        )?;
        let region = GrayImage::from_fn(right - left, bottom - top, |x, y| {
            Luma([if labels.get_pixel(left + x, top + y)[0] == c.id {
                255
            } else {
                0
            }])
        });
        let keep_region = keep.map(|k| {
            image::imageops::crop_imm(k, left, top, right - left, bottom - top).to_image()
        });
        let region = protect(&dilate(&region, 3), keep_region.as_ref())?;
        let crop =
            image::imageops::crop_imm(&out, left, top, right - left, bottom - top).to_image();
        let rgb = resize_rgb(&crop, 512, 512, Filter::Bicubic);
        let msk = resize_gray(&region, 512, 512, Filter::Bilinear);
        let count = 512 * 512;
        let mut values = vec![0.0; count * 3];
        for (i, p) in rgb.pixels().enumerate() {
            for c in 0..3 {
                values[c * count + i] = f32::from(p[c]) / 255.0;
            }
        }
        let inputs = [
            TensorData {
                shape: vec![1, 3, 512, 512],
                values,
            },
            TensorData {
                shape: vec![1, 1, 512, 512],
                values: msk
                    .pixels()
                    .map(|p| if p[0] > 64 { 1.0 } else { 0.0 })
                    .collect(),
            },
        ];
        let tensor = engine.infer("lama", &inputs, log)?;
        if tensor.values.len() != count * 3 || tensor.values.iter().any(|v| !v.is_finite()) {
            return Err(Error::Image("invalid LaMa output".into()));
        }
        let scale = if tensor
            .values
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max)
            <= 1.5
        {
            255.0
        } else {
            1.0
        };
        let fill = RgbImage::from_fn(512, 512, |x, y| {
            image::Rgb(std::array::from_fn(|c| {
                (tensor.values[c * count + y as usize * 512 + x as usize] * scale).clamp(0.0, 255.0)
                    as u8
            }))
        });
        let fill = resize_rgb(&fill, crop.width(), crop.height(), Filter::Bicubic);
        let soft = image::imageops::blur(&region, (grow as f32 / 2.0).max(1.0));
        blend_fill(&mut out, &fill, &soft, mask, keep, left, top);
        if let Some(log) = log {
            log(&format!(
                "LaMa: область {}/{} ({}×{})",
                i + 1,
                components.len(),
                right - left,
                bottom - top
            ));
        }
    }
    Ok(preserve_alpha(out, im))
}

pub async fn codex_fill(
    runner: &dyn CodexRunner,
    workdir: &std::path::Path,
    im: &DynamicImage,
    mask: &GrayImage,
    hint: &str,
    keep: Option<&GrayImage>,
    control: (CancellationToken, Option<CodexLog>),
) -> Result<(DynamicImage, String)> {
    check_mask(im, mask, keep)?;
    let (w, h) = (im.width(), im.height());
    let grow = (py_round(f64::from(w.max(h)) * 0.008) as u32).max(3);
    let binary = GrayImage::from_fn(w, h, |x, y| {
        Luma([if mask.get_pixel(x, y)[0] > 127 {
            255
        } else {
            0
        }])
    });
    let m = protect(&dilate(&binary, grow), keep)?;
    let selected: Vec<_> = m
        .enumerate_pixels()
        .filter(|(_, _, p)| p[0] > 0)
        .map(|(x, y, _)| (x, y))
        .collect();
    if selected.is_empty() {
        return Err(Error::BadInput("Маска пустая".into()));
    }
    let bbox = [
        selected.iter().map(|p| p.0).min().unwrap() as f64,
        selected.iter().map(|p| p.1).min().unwrap() as f64,
        (selected.iter().map(|p| p.0).max().unwrap() + 1) as f64,
        (selected.iter().map(|p| p.1).max().unwrap() + 1) as f64,
    ];
    let (left, top, right, bottom) =
        crop_box(bbox, w, h, 768.min(w).min(h), &[1.0, 2.0 / 3.0, 3.0 / 2.0])?;
    let crop = im.crop_imm(left, top, right - left, bottom - top).to_rgb8();
    let region = image::imageops::crop_imm(&m, left, top, right - left, bottom - top).to_image();
    let temp = tempfile::Builder::new()
        .prefix("_fill-")
        .tempdir_in(workdir)?;
    crop.save(temp.path().join("fill_src.png"))
        .map_err(|e| Error::Image(e.to_string()))?;
    let mut visual = crop.clone();
    for (x, y, p) in visual.enumerate_pixels_mut() {
        if region.get_pixel(x, y)[0] > 127 {
            *p = image::Rgb([255, 0, 255]);
        }
    }
    visual
        .save(temp.path().join("fill_mask.png"))
        .map_err(|e| Error::Image(e.to_string()))?;
    let hint = if hint.trim().is_empty() {
        String::new()
    } else {
        format!("What should be there instead (user hint): {}", hint.trim())
    };
    let prompt = lumo_codex::runner::format_prompt(
        crate::prompts::CODEX_FILL_TEMPLATE,
        &[
            ("src", "fill_src.png"),
            ("vis", "fill_mask.png"),
            ("out", "fill_out.png"),
            ("hint", &hint),
        ],
    );
    let req = Request::new(
        temp.path(),
        prompt,
        vec![
            temp.path().join("fill_src.png"),
            temp.path().join("fill_mask.png"),
        ],
    ).task(Task::Inpaint { instruction: format!("Edit the first image. The second image marks the removal area in magenta. Replace it with a natural continuation of its surroundings. Preserve framing and composition. Never return the magenta overlay. {hint}") });
    let (cancel, log) = control;
    let run = runner.run(req, cancel.clone(), log.clone()).await?;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled("Отменено".into()));
    }
    let generated = runner.finish(Role::Image, &run, temp.path(), "fill_out.png", log.as_ref())?;
    let fill = image::open(generated)
        .map_err(|e| Error::Image(e.to_string()))?
        .to_rgb8();
    let fill = resize_rgb(&fill, crop.width(), crop.height(), Filter::Lanczos);
    let soft = image::imageops::blur(&region, (grow as f32 / 2.0).max(1.0));
    let mut out = im.to_rgb8();
    blend_fill(&mut out, &fill, &soft, mask, keep, left, top);
    Ok((preserve_alpha(out, im), run.last_message))
}

pub fn main_subject_alpha(
    engine: &dyn Segmenter,
    im: &DynamicImage,
    log: Log<'_>,
) -> Result<GrayImage> {
    let mut soft = subject_mask(engine, im, log)?;
    let binary = GrayImage::from_fn(soft.width(), soft.height(), |x, y| {
        Luma([if soft.get_pixel(x, y)[0] > 127 {
            255
        } else {
            0
        }])
    });
    let (labels, comps) = label_components(&binary, 256, 0.0005)?;
    if comps.len() > 1 {
        let keep = GrayImage::from_fn(soft.width(), soft.height(), |x, y| {
            Luma([if labels.get_pixel(x, y)[0] == comps[0].id {
                255
            } else {
                0
            }])
        });
        let keep = image::imageops::blur(
            &dilate(
                &keep,
                (py_round(f64::from(im.width().max(im.height())) * 0.01) as u32).max(5),
            ),
            3.0,
        );
        for (p, k) in soft.pixels_mut().zip(keep.pixels()) {
            p[0] = (u32::from(p[0]) * u32::from(k[0]) / 255) as u8;
        }
    }
    Ok(soft)
}

fn blur_background(rgb: &RgbImage, alpha: &GrayImage, radius: f32) -> RgbImage {
    let binary = GrayImage::from_fn(alpha.width(), alpha.height(), |x, y| {
        Luma([if alpha.get_pixel(x, y)[0] > 20 {
            255
        } else {
            0
        }])
    });
    let mask = dilate(&binary, 5);
    let weighted = RgbaImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let w = 255 - mask.get_pixel(x, y)[0];
        let p = rgb.get_pixel(x, y);
        Rgba([
            (u32::from(p[0]) * u32::from(w) / 255) as u8,
            (u32::from(p[1]) * u32::from(w) / 255) as u8,
            (u32::from(p[2]) * u32::from(w) / 255) as u8,
            w,
        ])
    });
    let num = image::imageops::blur(&weighted, radius);
    let wide = image::imageops::blur(rgb, radius * 2.0);
    RgbImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let p = num.get_pixel(x, y);
        let weight = f32::from(p[3]) / 255.0;
        if weight < 0.06 {
            *wide.get_pixel(x, y)
        } else {
            image::Rgb(std::array::from_fn(|c| {
                (f32::from(p[c]) / weight.max(0.001)).clamp(0.0, 255.0) as u8
            }))
        }
    })
}

pub fn remove_background(
    engine: &dyn Segmenter,
    im: &DynamicImage,
    mode: &str,
    color: &str,
    blur: u32,
    log: Log<'_>,
) -> Result<DynamicImage> {
    if !["transparent", "color", "blur"].contains(&mode) {
        return Err(Error::BadInput("bad mode".into()));
    }
    let color_channels = if mode == "color" {
        Some(background_color(color)?)
    } else {
        None
    };
    let rgb = im.to_rgb8();
    let alpha = main_subject_alpha(engine, im, log)?;
    if mode == "transparent" {
        return Ok(DynamicImage::ImageRgba8(RgbaImage::from_fn(
            rgb.width(),
            rgb.height(),
            |x, y| {
                let p = rgb.get_pixel(x, y);
                Rgba([p[0], p[1], p[2], alpha.get_pixel(x, y)[0]])
            },
        )));
    }
    let bg = if mode == "blur" {
        blur_background(
            &rgb,
            &alpha,
            (im.width().max(im.height()) as f32 * blur.clamp(1, 100) as f32 / 100.0 * 0.02)
                .max(1.0),
        )
    } else {
        RgbImage::from_pixel(
            rgb.width(),
            rgb.height(),
            image::Rgb(color_channels.unwrap()),
        )
    };
    Ok(DynamicImage::ImageRgb8(RgbImage::from_fn(
        rgb.width(),
        rgb.height(),
        |x, y| {
            let (p, b, a) = (
                rgb.get_pixel(x, y),
                bg.get_pixel(x, y),
                u32::from(alpha.get_pixel(x, y)[0]),
            );
            image::Rgb(std::array::from_fn(|c| {
                ((u32::from(p[c]) * a + u32::from(b[c]) * (255 - a) + 127) / 255) as u8
            }))
        },
    )))
}

pub fn background_color(color: &str) -> Result<[u8; 3]> {
    let color = color.trim_start_matches('#');
    let mut channels = [255; 3];
    if color.len() == 6 {
        if !color.is_ascii() {
            return Err(Error::BadInput("invalid background color".into()));
        }
        for (i, value) in channels.iter_mut().enumerate() {
            *value = u8::from_str_radix(&color[2 * i..2 * i + 2], 16)
                .map_err(|_| Error::BadInput("invalid background color".into()))?;
        }
    }
    Ok(channels)
}
