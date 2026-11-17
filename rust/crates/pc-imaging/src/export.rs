//! Export bytes without changing the source or its version tree.

use image::{codecs::jpeg::JpegEncoder, DynamicImage, ImageFormat, Rgb, RgbImage};
use pc_core::{Error, Result};
use std::io::Cursor;

use crate::resample::{resize_rgb, resize_rgba, thumbnail_size, Filter};

#[derive(Clone, Copy, Debug)]
pub enum Format {
    Jpeg,
    Webp,
    Png,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => ".jpg",
            Self::Webp => ".webp",
            Self::Png => ".png",
        }
    }
    pub fn mime(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Png => "image/png",
        }
    }
}

pub fn encode(
    im: &DynamicImage,
    format: Format,
    quality: u8,
    max_side: Option<u32>,
) -> Result<Vec<u8>> {
    if max_side == Some(0) || im.width() == 0 || im.height() == 0 {
        return Err(Error::BadInput("image dimensions must be positive".into()));
    }
    let resized = max_side
        .and_then(|max| thumbnail_size(im.width(), im.height(), max, max))
        .map(|(w, h)| {
            if im.color().has_alpha() {
                DynamicImage::ImageRgba8(resize_rgba(&im.to_rgba8(), w, h, Filter::Lanczos))
            } else {
                DynamicImage::ImageRgb8(resize_rgb(&im.to_rgb8(), w, h, Filter::Lanczos))
            }
        });
    let im = resized.as_ref().unwrap_or(im);
    let quality = quality.clamp(1, 100);
    let err = |e: image::ImageError| Error::Image(e.to_string());
    let mut bytes = Vec::new();
    match format {
        Format::Jpeg => {
            let rgba = im.to_rgba8();
            let rgb = RgbImage::from_fn(im.width(), im.height(), |x, y| {
                let p = rgba.get_pixel(x, y);
                let a = u32::from(p[3]);
                Rgb(std::array::from_fn(|i| {
                    ((u32::from(p[i]) * a + 255 * (255 - a) + 127) / 255) as u8
                }))
            });
            JpegEncoder::new_with_quality(&mut bytes, quality)
                .encode_image(&DynamicImage::ImageRgb8(rgb))
                .map_err(err)?;
        }
        Format::Png => im
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .map_err(err)?,
        Format::Webp => {
            let rgba = im.to_rgba8();
            let encoder = webp::Encoder::from_rgba(rgba.as_raw(), im.width(), im.height());
            let encoded = encoder
                .encode_simple(false, f32::from(quality))
                .map_err(|e| Error::Image(format!("WebP: {e:?}")))?;
            bytes.extend_from_slice(&encoded);
        }
    }
    Ok(bytes)
}
