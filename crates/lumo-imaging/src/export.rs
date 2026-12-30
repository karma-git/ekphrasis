//! Export bytes without changing the source or its version tree.

use image::{
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
    DynamicImage, ImageEncoder, Rgb, RgbImage,
};
use lumo_core::{upload::srgb_profile, Error, Result};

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

/// Encode a standalone sRGB image without attaching any photo EXIF.
pub fn encode(
    im: &DynamicImage,
    format: Format,
    quality: u8,
    max_side: Option<u32>,
) -> Result<Vec<u8>> {
    encode_with_exif(im, format, quality, max_side, None)
}

/// Attach the imported EXIF to any version. Its orientation has already been
/// reset on import. The output profile always describes the working pixels.
pub fn encode_with_exif(
    im: &DynamicImage,
    format: Format,
    quality: u8,
    max_side: Option<u32>,
    exif: Option<Vec<u8>>,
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
    let icc = srgb_profile()?;
    let mut bytes = Vec::new();
    match format {
        Format::Jpeg => {
            // The APP1 length includes two length bytes and a six-byte Exif header.
            if exif
                .as_ref()
                .is_some_and(|e| e.len() > u16::MAX as usize - 8)
            {
                return Err(Error::BadInput(
                    "EXIF too large for JPEG. Strip metadata or choose PNG/WebP.".into(),
                ));
            }
            let rgba = im.to_rgba8();
            let rgb = RgbImage::from_fn(im.width(), im.height(), |x, y| {
                let p = rgba.get_pixel(x, y);
                let a = u32::from(p[3]);
                Rgb(std::array::from_fn(|i| {
                    ((u32::from(p[i]) * a + 255 * (255 - a) + 127) / 255) as u8
                }))
            });
            let mut encoder = JpegEncoder::new_with_quality(&mut bytes, quality);
            set_metadata(&mut encoder, icc, exif)?;
            encoder.encode_image(&rgb).map_err(err)?;
        }
        Format::Png => {
            let mut encoder = PngEncoder::new(&mut bytes);
            set_metadata(&mut encoder, icc, exif)?;
            im.write_with_encoder(encoder).map_err(err)?;
        }
        Format::Webp => {
            let rgba = im.to_rgba8();
            let encoder = webp::Encoder::from_rgba(rgba.as_raw(), im.width(), im.height());
            let encoded = encoder
                .encode_simple(false, f32::from(quality))
                .map_err(|e| Error::Image(format!("WebP: {e:?}")))?;
            bytes = webp_metadata(&encoded, im.width(), im.height(), &icc, exif.as_deref())?;
        }
    }
    Ok(bytes)
}

fn set_metadata(
    encoder: &mut impl ImageEncoder,
    icc: Vec<u8>,
    exif: Option<Vec<u8>>,
) -> Result<()> {
    encoder
        .set_icc_profile(icc)
        .map_err(|e| Error::Image(e.to_string()))?;
    if let Some(data) = exif {
        encoder
            .set_exif_metadata(data)
            .map_err(|e| Error::Image(e.to_string()))?;
    }
    Ok(())
}

// The image crate's WebP encoder only supports lossless compression. Keep the
// quality-controlled libwebp bitstream and wrap its chunks in extended WebP.
// https://developers.google.com/speed/webp/docs/riff_container
fn webp_metadata(
    input: &[u8],
    width: u32,
    height: u32,
    icc: &[u8],
    exif: Option<&[u8]>,
) -> Result<Vec<u8>> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], bytes: &[u8]) -> Result<()> {
        let size =
            u32::try_from(bytes.len()).map_err(|_| Error::Image("WebP chunk too large".into()))?;
        out.extend_from_slice(kind);
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(bytes);
        if size % 2 == 1 {
            out.push(0);
        }
        Ok(())
    }

    // libwebp emits VP8 for opaque images or VP8X + ALPH + VP8 otherwise.
    let invalid = || Error::Image("Unexpected libwebp output".into());
    let (alpha, image_chunks) = match input.get(12..16) {
        Some(b"VP8 ") => (0, &input[12..]),
        Some(b"VP8X") if input.get(16..20) == Some(&10u32.to_le_bytes()) => {
            let payload = input.get(30..).ok_or_else(invalid)?;
            (input[20] & 0x10, payload)
        }
        _ => return Err(invalid()),
    };
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    let mut header = [0; 10];
    header[0] = 0x20 | alpha | if exif.is_some() { 0x08 } else { 0 };
    header[4..7].copy_from_slice(&(width - 1).to_le_bytes()[..3]);
    header[7..10].copy_from_slice(&(height - 1).to_le_bytes()[..3]);
    chunk(&mut out, b"VP8X", &header)?;
    chunk(&mut out, b"ICCP", icc)?;
    out.extend_from_slice(image_chunks);
    if let Some(exif) = exif {
        chunk(&mut out, b"EXIF", exif)?;
    }
    let size = u32::try_from(out.len() - 8).map_err(|_| Error::Image("WebP too large".into()))?;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_exif_cannot_overflow_jpeg_app1_length() {
        let photo = DynamicImage::new_rgb8(1, 1);
        let exif = vec![0; u16::MAX as usize - 7];
        let error = encode_with_exif(&photo, Format::Jpeg, 90, None, Some(exif)).unwrap_err();
        assert!(matches!(error, Error::BadInput(_)));
    }
}
