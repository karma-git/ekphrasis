//! Pixel parity with the original Python tools (R2.7): frozen reference files in `tests/fixtures/golden`.

use std::path::PathBuf;

use image::DynamicImage;
use lumo_imaging::adjust::render;
use lumo_imaging::geometry::geometry;
use lumo_imaging::ops::parse_ops;
use lumo_imaging::ops::Ops;
use lumo_imaging::smart::{auto_adjust, smart_crop};
use serde_json::Value;

pub const SOURCES: [&str; 3] = ["landscape", "portrait", "alpha"];

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/golden")
}

fn expected() -> Value {
    serde_json::from_slice(&std::fs::read(golden().join("expected.json")).unwrap()).unwrap()
}

fn load(name: &str) -> DynamicImage {
    image::open(golden().join(name)).unwrap()
}

/// Mean absolute difference over all channels, in 0..255 units; sizes must match exactly.
fn mean_diff(a: &DynamicImage, b: &DynamicImage) -> f64 {
    assert_eq!(a.color().has_alpha(), b.color().has_alpha(), "alpha");
    assert_eq!((a.width(), a.height()), (b.width(), b.height()), "size");
    let (a, b) = (a.to_rgba8(), b.to_rgba8());
    let total: u64 = a
        .as_raw()
        .iter()
        .zip(b.as_raw())
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    total as f64 / a.as_raw().len() as f64
}

fn check_ops(
    range: std::ops::RangeInclusive<usize>,
    render: impl Fn(&DynamicImage, &lumo_imaging::ops::Ops) -> DynamicImage,
) {
    let exp = expected();
    let ops = exp["ops"].as_array().unwrap();
    for src in SOURCES {
        let im = load(&format!("src_{src}.png"));
        for i in range.clone() {
            let parsed = parse_ops(&ops[i]).unwrap();
            let key = format!("{src}_{i:02}");
            let out = render(&im, &parsed);
            let want = load(&format!("{key}.png"));
            let diff = mean_diff(&out, &want);
            assert!(diff <= 1.0, "{key}: mean diff {diff:.3} > 1/255");
            assert_eq!(
                parsed.describe((out.width(), out.height())),
                exp["describe"][&key].as_str().unwrap(),
                "{key}"
            );
            assert_eq!(parsed.to_json(), exp["parsed"][i], "{key}");
        }
    }
}

#[test]
fn geometry_matches_python() {
    check_ops(0..=7, geometry);
}

#[test]
fn light_and_colour_match_python() {
    check_ops(8..=11, render);
}

#[test]
fn auto_adjust_matches_python() {
    let exp = expected();
    for src in SOURCES {
        let got = auto_adjust(&load(&format!("src_{src}.png")));
        let want = exp["auto"][src].as_object().unwrap();
        let keys: Vec<&str> = got.0.iter().map(|(k, _)| k.as_str()).collect();
        let want_keys: Vec<&str> = want.keys().map(String::as_str).collect();
        assert_eq!(keys, want_keys, "{src}");
        for (k, v) in &got.0 {
            let w = want[k].as_f64().unwrap();
            assert!((v - w).abs() <= 0.01, "{src}.{k}: {v} vs {w}");
        }
    }
}

#[test]
fn smart_crop_matches_python() {
    let exp = expected();
    for src in SOURCES {
        let got = smart_crop(&load(&format!("src_{src}.png")), &Ops::default(), 0.8);
        let want = &exp["smartcrop"][src];
        for (k, v) in [("x", got.x), ("y", got.y), ("w", got.w), ("h", got.h)] {
            let w = want[k].as_f64().unwrap();
            assert!((v - w).abs() <= 0.01, "{src}.{k}: {v} vs {w}");
        }
    }
}

#[test]
fn lut_and_cube_match_python() {
    use lumo_imaging::color::{apply_lut, read_cube, write_cube};
    let lut = read_cube(&golden().join("test.cube")).unwrap();
    let root = lumo_core::testing::test_root();
    let cube = root.path().join("roundtrip.cube");
    write_cube(&cube, &lut, "Тест golden").unwrap();
    assert_eq!(
        std::fs::read(cube).unwrap(),
        std::fs::read(golden().join("test.cube")).unwrap()
    );
    let result = apply_lut(&load("src_landscape.png"), &lut);
    assert!(mean_diff(&result, &load("lut_landscape.png")) <= 1.0);
    let alpha = load("src_alpha.png");
    let result = apply_lut(&alpha, &lut).to_rgba8();
    for (a, b) in alpha.to_rgba8().pixels().zip(result.pixels()) {
        assert_eq!(a[3], b[3]);
    }
}

#[test]
fn lab_and_harmonize_match_python() {
    use lumo_imaging::color::{color_distance, harmonize, lab_to_rgb, rgb_to_lab};
    let exp = expected();
    for (rgb, lab) in exp["lab"]["input"]
        .as_array()
        .unwrap()
        .iter()
        .zip(exp["lab"]["output"].as_array().unwrap())
    {
        let rgb: [f32; 3] = std::array::from_fn(|i| rgb[i].as_f64().unwrap() as f32);
        let got = rgb_to_lab(rgb);
        for i in 0..3 {
            assert!((f64::from(got[i]) - lab[i].as_f64().unwrap()).abs() < 0.001);
            assert!((lab_to_rgb(got)[i] - rgb[i]).abs() < 0.001);
        }
    }
    let (im, reference) = (load("src_landscape.png"), load("src_portrait.png"));
    let (result, before, after) = harmonize(&im, &reference, 0.6);
    assert!(mean_diff(&result, &load("harmonized_landscape.png")) <= 1.0);
    assert!((f64::from(before) - exp["harmonize"]["before"].as_f64().unwrap()).abs() < 0.11);
    assert!((f64::from(after) - exp["harmonize"]["after"].as_f64().unwrap()).abs() < 0.11);
    assert_eq!(color_distance(&im, &im), 0.0);
    assert_eq!(harmonize(&im, &reference, 0.0).0.as_bytes(), im.as_bytes());
    let alpha = load("src_alpha.png");
    let out = harmonize(&alpha, &reference, 1.0).0.to_rgba8();
    for (a, b) in alpha.to_rgba8().pixels().zip(out.pixels()) {
        assert_eq!(a[3], b[3]);
    }
}

#[test]
fn chart_and_invalid_cube() {
    use lumo_imaging::color::{make_chart, read_chart, read_cube, Lut, LUT_SIZE};
    let chart = make_chart(LUT_SIZE).unwrap();
    let lut = read_chart(&chart, LUT_SIZE).unwrap().unwrap();
    let identity = Lut::identity(LUT_SIZE).unwrap();
    for (a, b) in lut.colors.iter().zip(identity.colors.iter()) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() <= 1.0 / 255.0);
        }
    }
    assert!(read_chart(&load("src_landscape.png"), LUT_SIZE)
        .unwrap()
        .is_none());
    assert!(Lut::identity(1).is_err());
    let root = lumo_core::testing::test_root();
    let path = root.path().join("bad.cube");
    for invalid in [
        "LUT_3D_SIZE 3000000000",
        "LUT_3D_SIZE 2\n0 0 0",
        "LUT_3D_SIZE nope",
        "LUT_3D_SIZE 2\n0 NaN 0",
    ] {
        std::fs::write(&path, invalid).unwrap();
        assert!(read_cube(&path).is_err());
    }
}

#[test]
fn export_formats_dimensions_alpha_and_quality() {
    use lumo_imaging::export::{encode, Format};
    let source = load("src_alpha.png");
    for format in [Format::Jpeg, Format::Webp, Format::Png] {
        let bytes = encode(&source, format, 92, Some(35)).unwrap();
        let out = image::load_from_memory(&bytes).unwrap();
        assert_eq!((out.width(), out.height()), (35, 35));
        if !matches!(format, Format::Jpeg) {
            assert!(out.color().has_alpha());
        }
        let original =
            image::load_from_memory(&encode(&source, format, 92, Some(500)).unwrap()).unwrap();
        assert_eq!((original.width(), original.height()), (70, 70));
    }
    for format in [Format::Jpeg, Format::Webp] {
        assert_ne!(
            encode(&source, format, 10, None).unwrap(),
            encode(&source, format, 95, None).unwrap()
        );
    }
    let transparent = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        8,
        8,
        image::Rgba([0, 0, 0, 0]),
    ));
    let jpeg = image::load_from_memory(&encode(&transparent, Format::Jpeg, 100, None).unwrap())
        .unwrap()
        .to_rgb8();
    assert!(jpeg.pixels().all(|p| p.0.iter().all(|v| *v >= 254)));
    let png = image::load_from_memory(&encode(&source, Format::Png, 92, None).unwrap()).unwrap();
    assert_eq!(png.as_bytes(), source.as_bytes());
    assert!(encode(&source, Format::Png, 92, Some(0)).is_err());
}

#[test]
fn manual_controls_round_trip_through_recipe_v3() {
    check_ops(0..=11, |image, ops| {
        let spec = ops.recipe();
        if ops.is_noop() {
            return image.clone();
        }
        let recipe = lumo_imaging::tools::inline_recipe(&spec).unwrap();
        assert_eq!(recipe.snapshot(), spec);
        recipe.apply(image).unwrap()
    });
}
