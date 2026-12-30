//! Explicit manual verification; ordinary tests never download models.
use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage};
use lumo_core::store::Root;
use lumo_masks::runtime::OrtSegmenter;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Root::resolve(Some(
        std::env::args_os()
            .nth(1)
            .expect("usage: lama_smoke ROOT")
            .into(),
    ))?;
    root.ensure_dirs()?;
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(96, 64, |x, y| {
        Rgb(if (35..55).contains(&x) && (20..45).contains(&y) {
            [20, 20, 20]
        } else {
            [150 + (x / 8) as u8, 180 + (y / 8) as u8, 200]
        })
    }));
    let mask = GrayImage::from_fn(96, 64, |x, y| {
        Luma([if (32..58).contains(&x) && (17..48).contains(&y) {
            255
        } else {
            0
        }])
    });
    let engine = OrtSegmenter::new(root.clone());
    let out = lumo_masks::editing::lama_fill(
        &engine,
        &image,
        &mask,
        None,
        Some(&|line| eprintln!("{line}")),
    )?;
    let rgb = out.to_rgb8();
    for (x, y, p) in image.to_rgb8().enumerate_pixels() {
        if mask.get_pixel(x, y)[0] == 0 {
            assert_eq!(rgb.get_pixel(x, y), p);
        }
    }
    out.save(root.base().join("lama-smoke.png"))?;
    println!("{}", root.base().join("lama-smoke.png").display());
    Ok(())
}
