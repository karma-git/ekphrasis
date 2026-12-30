use std::sync::atomic::{AtomicUsize, Ordering};

use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage, Rgba, RgbaImage};
use lumo_imaging::recipe::{MaskSource, Recipe};
use lumo_imaging::tools::inline_recipe;
use serde_json::{json, Value};

fn stack(ops: Value) -> Recipe {
    inline_recipe(&json!({"version":3,"ops":ops})).unwrap()
}

fn solid(rgb: [u8; 3]) -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_pixel(32, 20, Rgb(rgb)))
}

#[test]
fn hsl_targets_each_hue_and_blends_across_red() {
    let colors = [
        ("red", [1., 0., 0.]),
        ("orange", [1., 0.5, 0.]),
        ("yellow", [1., 1., 0.]),
        ("green", [0., 1., 0.]),
        ("aqua", [0., 1., 1.]),
        ("blue", [0., 0., 1.]),
        ("purple", [0.5, 0., 1.]),
        ("magenta", [1., 0., 1.]),
    ];
    for (name, x) in colors {
        let recipe = stack(json!([{"op":"hsl","bands":{(name):{"saturation":-100}}}]));
        assert!(recipe.is_color_only());
        assert_eq!(recipe.color_pixel(x), [0.5; 3]);
        assert_eq!(recipe.color_pixel([0.3; 3]), [0.3; 3]);
        for (other, rgb) in colors {
            if other != name {
                assert_eq!(recipe.color_pixel(rgb), rgb);
            }
        }
    }
    let recipe = stack(json!([{"op":"hsl","bands":{"red":{"hue":120,"luminance":50}}}]));
    assert_eq!(recipe.color_pixel([1., 0., 0.]), [0.5, 1., 0.5]);
    for px in [[1., 0., 0.01], [1., 0.01, 0.]] {
        assert!(recipe.color_pixel(px)[1] > 0.99);
    }
}

#[test]
fn normalize_is_per_frame_precedes_grading_and_only_corrects_light_and_white_balance() {
    let normalize = stack(json!([{"op":"auto_normalize"}]));
    let dark = solid([50; 3]);
    let bright = solid([175; 3]);
    assert!(normalize.apply(&dark).unwrap().to_rgb8()[(0, 0)][0] > 50);
    assert!(normalize.apply(&bright).unwrap().to_rgb8()[(0, 0)][0] < 175);
    let warm = solid([120, 110, 100]);
    let corrected = normalize.apply(&warm).unwrap().to_rgb8()[(0, 0)].0;
    assert!(corrected[0] - corrected[2] < 20);
    let order_a = stack(json!([{"op":"auto_normalize"},{"op":"adjust","exposure":1.0}]));
    let order_b = stack(json!([{"op":"adjust","exposure":1.0},{"op":"auto_normalize"}]));
    assert_eq!(order_a.apply(&warm).unwrap(), order_b.apply(&warm).unwrap());
    assert_eq!(order_a.snapshot(), order_b.snapshot());
    assert_eq!(order_b.snapshot()["ops"][0]["op"], "auto_normalize");
    assert!(!order_b.is_color_only());
    assert_eq!(normalize.color_pixel([0.3; 3]), [0.3; 3]);
    assert_eq!(
        stack(json!([{"op":"auto_normalize","strength":0}]))
            .apply(&warm)
            .unwrap(),
        warm
    );
}

#[test]
fn local_contrast_preserves_alpha_and_strengthens_edges() {
    let source = DynamicImage::ImageRgba8(RgbaImage::from_fn(64, 8, |x, _| {
        let v = if x < 32 { 100 } else { 145 };
        Rgba([v, v, v, x as u8])
    }));
    for op in ["clarity", "dehaze"] {
        let recipe = stack(json!([{"op":op,"amount":0.8}]));
        let result = recipe.apply(&source).unwrap().to_rgba8();
        assert_eq!(result[(31, 1)][3], 31);
        assert!(result[(32, 1)][0] - result[(31, 1)][0] > 45);
        assert!(!recipe.is_color_only());
        assert_eq!(
            stack(json!([{"op":op,"amount":0}])).apply(&source).unwrap(),
            source
        );
    }
}

#[test]
fn scoped_adjustments_share_masks_until_geometry_changes() {
    let source = solid([80; 3]);
    let count = AtomicUsize::new(0);
    let resolver = |source, im: &DynamicImage| {
        assert_eq!(source, MaskSource::Subject);
        count.fetch_add(1, Ordering::SeqCst);
        Ok(GrayImage::from_fn(im.width(), im.height(), |x, _| {
            Luma([if x < im.width() / 2 { 255 } else { 0 }])
        }))
    };
    let recipe = stack(json!([
        {"op":"adjust","exposure":1,"mask":"subject"},
        {"op":"adjust","exposure":-1,"mask":"background"},
        {"op":"rotate","degrees":90},
        {"op":"adjust","temperature":35,"mask":{"target":"subject","invert":true,"feather":2}}
    ]));
    assert!(!recipe.is_color_only());
    assert_eq!(recipe.color_pixel([0.5; 3]), [0.5; 3]);
    let rendered = recipe
        .apply_with_masks(&source, &resolver)
        .unwrap()
        .to_rgb8();
    assert_eq!(count.load(Ordering::SeqCst), 2);
    assert_eq!(rendered.dimensions(), (20, 32));
    assert!(rendered[(0, 0)][0] > 80 && rendered[(0, 31)][0] < 80);
    let red = |x| rendered[(x, 0)][0];
    assert!(red(0) < red(10) && red(10) < red(19));
}

#[test]
fn empty_detections_skip_even_on_inversion_and_missing_models_fail_closed() {
    let source = solid([100, 150, 200]);
    let recipe = stack(json!([
        {"op":"bw","mask":{"target":"people","invert":true}},
        {"op":"clarity","amount":1,"mask":"background"}
    ]));
    assert!(recipe.apply(&source).is_err());
    assert!(recipe
        .apply_with_masks(&source, &|_, _| Ok(GrayImage::new(1, 1)))
        .is_err());
    let result = recipe
        .apply_with_masks(&source, &|_, im| {
            Ok(GrayImage::new(im.width(), im.height()))
        })
        .unwrap();
    assert_eq!(result, source);
}

#[test]
fn rejects_bad_scopes_and_invalid_bands() {
    for ops in [
        json!([{"op":"auto_normalize"},{"op":"auto_normalize"}]),
        json!([{"op":"auto_normalize","mask":"subject"}]),
        json!([{"op":"resize","max_side":120,"mask":"subject"}]),
        json!([{"op":"bw","mask":"sky"}]),
        json!([{"op":"bw","mask":{"target":"subject","typo":1}}]),
        json!([{"op":"hsl","bands":{}}]),
        json!([{"op":"hsl","bands":{"pink":{"hue":0}}}]),
        json!([{"op":"hsl","bands":{"orange":{"luma":0}}}]),
        json!([{"op":"canvas","crop":{"w":0,"h":0.4,"x":0.1,"y":0.1}}]),
    ] {
        assert!(inline_recipe(&json!({"ops":ops})).is_err(), "{ops}");
    }
}
