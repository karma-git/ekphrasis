use image::{DynamicImage, GrayImage, Luma, Rgba, RgbaImage};
use lumo_core::{Error, Result};
use lumo_masks::editing::{lama_fill, read_mask, remove_background};
use lumo_masks::runtime::{Log, Segmenter, TensorData};

struct Fake;
impl Segmenter for Fake {
    fn infer(&self, key: &str, inputs: &[TensorData], _log: Log<'_>) -> Result<TensorData> {
        match key {
            "lama" => {
                assert_eq!(inputs[0].shape, [1, 3, 512, 512]);
                assert_eq!(inputs[1].shape, [1, 1, 512, 512]);
                let mut values = vec![0.0; 3 * 512 * 512];
                values[..512 * 512].fill(1.0);
                Ok(TensorData {
                    shape: vec![1, 3, 512, 512],
                    values,
                })
            }
            "subject" => Ok(TensorData {
                shape: vec![1, 1, 8, 8],
                values: (0..64)
                    .map(|i| {
                        if (2..6).contains(&(i % 8)) && (1..7).contains(&(i / 8)) {
                            1.0
                        } else {
                            0.0
                        }
                    })
                    .collect(),
            }),
            _ => Err(Error::BadInput("fake model unavailable".into())),
        }
    }
}

fn photo() -> DynamicImage {
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(32, 24, Rgba([10, 30, 60, 191])))
}

#[test]
fn lama_changes_only_selected_pixels_and_keeps_alpha_and_protection() {
    let original = photo();
    let mask = GrayImage::from_fn(32, 24, |x, y| {
        Luma([if (10..20).contains(&x) && (6..18).contains(&y) {
            255
        } else {
            0
        }])
    });
    let keep = GrayImage::from_fn(32, 24, |x, y| {
        Luma([if x == 15 && y == 12 { 255 } else { 0 }])
    });
    let out = lama_fill(&Fake, &original, &mask, Some(&keep), None)
        .unwrap()
        .to_rgba8();
    for (x, y, p) in original.to_rgba8().enumerate_pixels() {
        assert_eq!(out.get_pixel(x, y)[3], p[3]);
        if mask.get_pixel(x, y)[0] == 0 || keep.get_pixel(x, y)[0] > 127 {
            assert_eq!(out.get_pixel(x, y), p);
        }
    }
    assert_ne!(out.get_pixel(12, 12), original.to_rgba8().get_pixel(12, 12));
    assert!(lama_fill(&Fake, &original, &GrayImage::new(32, 24), None, None).is_err());
}

#[test]
fn mask_reads_painted_alpha_and_opaque_luminance() {
    let mut stream = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(RgbaImage::from_fn(2, 1, |x, _| {
        Rgba([255, 40, 90, if x == 0 { 0 } else { 255 }])
    }))
    .write_to(&mut stream, image::ImageFormat::Png)
    .unwrap();
    let mask = read_mask(stream.get_ref(), (2, 1)).unwrap();
    assert_eq!(mask.as_raw(), &[0, 255]);
    let mut stream = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageLuma8(GrayImage::from_raw(2, 1, vec![0, 255]).unwrap())
        .write_to(&mut stream, image::ImageFormat::Png)
        .unwrap();
    assert_eq!(
        read_mask(stream.get_ref(), (2, 1)).unwrap().as_raw(),
        &[0, 255]
    );
}

#[test]
fn background_modes_preserve_foreground_and_produce_valid_images() {
    let original = photo();
    for mode in ["transparent", "color", "blur"] {
        let out = remove_background(&Fake, &original, mode, "#112233", 50, None).unwrap();
        assert_eq!((out.width(), out.height()), (32, 24));
        if mode == "transparent" {
            let out = out.to_rgba8();
            assert_eq!(out.get_pixel(0, 0)[3], 0);
            assert_eq!(out.get_pixel(16, 12)[3], 255);
        } else if mode == "color" {
            assert_eq!(out.to_rgb8().get_pixel(0, 0).0, [17, 34, 51]);
        }
        assert_eq!(&out.to_rgba8().get_pixel(16, 12).0[..3], &[10, 30, 60]);
    }
    assert!(remove_background(&Fake, &original, "bad", "#fff", 50, None).is_err());
}

#[tokio::test]
async fn codex_fill_uses_visual_mask_and_keeps_unselected_pixels() {
    struct FakeCodex;
    impl lumo_codex::runner::CodexRunner for FakeCodex {
        fn run<'a>(
            &'a self,
            request: lumo_codex::runner::Request,
            _cancel: tokio_util::sync::CancellationToken,
            _log: Option<lumo_codex::runner::Log>,
        ) -> lumo_codex::runner::RunFuture<'a> {
            Box::pin(async move {
                assert_eq!(request.images.len(), 2);
                assert!(request.prompt.contains("painted solid magenta"));
                let visual = image::open(&request.images[1]).unwrap().to_rgb8();
                assert!(visual.pixels().any(|p| p.0 == [255, 0, 255]));
                let size = image::image_dimensions(&request.images[0]).unwrap();
                image::RgbImage::from_pixel(size.0, size.1, image::Rgb([0, 255, 0]))
                    .save(request.workdir.join("fill_out.png"))
                    .unwrap();
                Ok(lumo_codex::runner::CodexRun {
                    recipe: None,
                    thread_id: None,
                    last_message: "Filled".into(),
                    returncode: Some(0),
                    started: std::time::SystemTime::now(),
                    log: vec![],
                })
            })
        }
    }
    let t = lumo_core::testing::test_root();
    let original = photo();
    let mask = GrayImage::from_fn(32, 24, |x, y| {
        Luma([if (10..20).contains(&x) && (6..18).contains(&y) {
            255
        } else {
            0
        }])
    });
    let (out, reply) = lumo_masks::editing::codex_fill(
        &FakeCodex,
        t.path(),
        &original,
        &mask,
        "remove",
        None,
        (tokio_util::sync::CancellationToken::new(), None),
    )
    .await
    .unwrap();
    assert_eq!(reply, "Filled");
    let out = out.to_rgba8();
    for (x, y, p) in original.to_rgba8().enumerate_pixels() {
        if mask.get_pixel(x, y)[0] == 0 {
            assert_eq!(out.get_pixel(x, y), p);
        }
    }
    assert_ne!(out.get_pixel(15, 12), original.to_rgba8().get_pixel(15, 12));
    assert!(std::fs::read_dir(t.path()).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("_fill-")));
}

#[test]
#[ignore = "manual: LUMO_TEST_MODELS points to downloaded ONNX files"]
fn real_lama_model() {
    let t = lumo_core::testing::test_root();
    let models = std::path::PathBuf::from(
        std::env::var_os("LUMO_TEST_MODELS").expect("LUMO_TEST_MODELS is required"),
    );
    std::fs::create_dir(t.path().join("models")).unwrap();
    std::fs::copy(
        models.join("lama_fp32.onnx"),
        t.path().join("models/lama_fp32.onnx"),
    )
    .unwrap();
    let mut root = lumo_core::store::Root::new(t.path());
    root.offline = true;
    let engine = lumo_masks::runtime::OrtSegmenter::new(root);
    let mask = GrayImage::from_fn(32, 24, |x, y| {
        Luma([if (10..20).contains(&x) && (6..18).contains(&y) {
            255
        } else {
            0
        }])
    });
    let out = lama_fill(&engine, &photo(), &mask, None, None).unwrap();
    assert_eq!((out.width(), out.height()), (32, 24));
}
