//! ImageIO downsamples JPEG during decoding, avoiding a full 24 MP RGB allocation.
use std::path::Path;

use core_foundation::base::{CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURLRef, CFURL};
use core_graphics::color_space::{kCGColorSpaceSRGB, CGColorSpace};
use core_graphics::context::CGContext;
use core_graphics::geometry::{CGPoint, CGRect, CGSize};
use core_graphics::image::{CGImage, CGImageAlphaInfo, CGImageByteOrderInfo};
use foreign_types::ForeignType;
use image::RgbaImage;

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageSourceCreateWithURL(url: CFURLRef, options: CFDictionaryRef) -> CFTypeRef;
    fn CGImageSourceCreateThumbnailAtIndex(
        source: CFTypeRef,
        index: usize,
        options: CFDictionaryRef,
    ) -> *mut core_graphics::sys::CGImage;
    static kCGImageSourceCreateThumbnailFromImageAlways: CFStringRef;
    static kCGImageSourceCreateThumbnailWithTransform: CFStringRef;
    static kCGImageSourceThumbnailMaxPixelSize: CFStringRef;
    static kCGImageSourceShouldCacheImmediately: CFStringRef;
}

pub fn jpeg(path: &Path, max_side: u32) -> Option<RgbaImage> {
    let extension = path.extension()?.to_str()?;
    if !extension.eq_ignore_ascii_case("jpg") && !extension.eq_ignore_ascii_case("jpeg") {
        return None;
    }
    let url = CFURL::from_path(path, false)?;
    // ImageIO returns a +1 CF object; CFType releases it at the end of this worker call.
    let raw_source =
        unsafe { CGImageSourceCreateWithURL(url.as_concrete_TypeRef(), std::ptr::null()) };
    if raw_source.is_null() {
        return None;
    }
    let source = unsafe { CFType::wrap_under_create_rule(raw_source) };
    let yes = CFBoolean::true_value().as_CFType();
    let size = CFNumber::from(max_side.clamp(1, 4096) as i32).as_CFType();
    // Framework constants are immortal CFStrings; dictionary retains all keys and values.
    let options = unsafe {
        CFDictionary::from_CFType_pairs(&[
            (
                CFString::wrap_under_get_rule(kCGImageSourceCreateThumbnailFromImageAlways),
                yes.clone(),
            ),
            (
                CFString::wrap_under_get_rule(kCGImageSourceCreateThumbnailWithTransform),
                yes.clone(),
            ),
            (
                CFString::wrap_under_get_rule(kCGImageSourceShouldCacheImmediately),
                yes,
            ),
            (
                CFString::wrap_under_get_rule(kCGImageSourceThumbnailMaxPixelSize),
                size,
            ),
        ])
    };
    let raw_image = unsafe {
        CGImageSourceCreateThumbnailAtIndex(source.as_CFTypeRef(), 0, options.as_concrete_TypeRef())
    };
    if raw_image.is_null() {
        return None;
    }
    // The Create result is owned by CGImage and is released after rasterization.
    let image = unsafe { CGImage::from_ptr(raw_image) };
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 || width.max(height) > 4096 {
        return None;
    }
    let space = CGColorSpace::create_with_name(unsafe { kCGColorSpaceSRGB })?;
    let info = CGImageAlphaInfo::CGImageAlphaPremultipliedLast as u32
        | CGImageByteOrderInfo::CGImageByteOrder32Big as u32;
    let mut context =
        CGContext::create_bitmap_context(None, width, height, 8, width * 4, &space, info);
    context.draw_image(
        CGRect::new(
            &CGPoint::new(0.0, 0.0),
            &CGSize::new(width as f64, height as f64),
        ),
        &image,
    );
    context.flush();
    RgbaImage::from_raw(width as u32, height as u32, context.data().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_preview_keeps_top_bottom_and_srgb_channels() {
        let root = lumo_core::testing::test_root();
        let path = root.path().join("two-colours.jpg");
        let im = image::RgbImage::from_fn(128, 64, |_, y| {
            image::Rgb(if y < 32 { [240, 10, 10] } else { [10, 10, 240] })
        });
        lumo_core::upload::save_jpeg(&image::DynamicImage::ImageRgb8(im), &path, 100).unwrap();
        let small = jpeg(&path, 64).expect("ImageIO JPEG decoder");
        assert_eq!(small.dimensions(), (64, 32));
        assert!(small.get_pixel(32, 4)[0] > 200 && small.get_pixel(32, 4)[2] < 50);
        assert!(small.get_pixel(32, 28)[2] > 200 && small.get_pixel(32, 28)[0] < 50);
        assert!(small.pixels().all(|pixel| pixel[3] == 255));
        assert!(jpeg(&root.path().join("missing.jpg"), 64).is_none());
    }
}
