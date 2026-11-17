use image::{DynamicImage, GrayImage, Luma, Rgb, RgbImage};
use pc_core::store::Root;
use pc_core::testing::test_root;
use pc_core::{Error, Result};
use pc_masks::morphology::{crop_box, dilate, label_components, protect};
use pc_masks::runtime::{ensure_model, Log, Segmenter, TensorData};
use pc_masks::segment::{decode_detections, detect_people, people_instances, segment};

struct Fake;
fn detection_tensor() -> TensorData {
    let mut values = vec![0.0; 8400 * 6];
    for (index, row) in [
        (0, [2.0, 2.0, 2.0_f32.ln(), 2.0_f32.ln(), 1.0, 0.9]),
        (1, [1.0, 2.0, 2.0_f32.ln(), 2.0_f32.ln(), 1.0, 0.8]),
    ] {
        values[index * 6..index * 6 + 6].copy_from_slice(&row);
    }
    TensorData {
        shape: vec![1, 8400, 6],
        values,
    }
}
impl Segmenter for Fake {
    fn infer(&self, key: &str, inputs: &[TensorData], _log: Log<'_>) -> Result<TensorData> {
        if key == "detector" {
            assert_eq!(inputs[0].shape, [1, 3, 640, 640]);
            assert_eq!(inputs[0].values[0], 30.0); // BGR, not normalized RGB
            return Ok(detection_tensor());
        }
        if key == "tiny" {
            assert_eq!(inputs[0].shape, [1, 3, 2, 2]);
            assert_eq!(inputs[0].values[0], 1.0 / 3.0);
            assert_eq!(inputs[0].values[8], 1.0);
            return Ok(TensorData {
                shape: vec![1, 1, 2, 2],
                values: vec![2.0, 4.0, 4.0, 2.0],
            });
        }
        if key == "people" {
            return Ok(TensorData {
                shape: vec![1, 1, 320, 320],
                values: vec![0.0; 320 * 320],
            });
        }
        Err(Error::BadInput("unsupported fake model".into()))
    }
}

#[test]
fn segmentation_normalizes_channels_and_resizes_mask() {
    let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(2, 2, Rgb([10, 20, 30])));
    let mask = segment(&Fake, "tiny", &image, 2, [0.0; 3], [1.0; 3], None).unwrap();
    assert_eq!(mask.as_raw(), &[0, 255, 255, 0]);
}

#[test]
fn detection_decodes_grid_and_suppresses_overlap() {
    let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(640, 640, Rgb([10, 20, 30])));
    let boxes = detect_people(&Fake, &image, 0.35, None).unwrap();
    assert_eq!(boxes.len(), 1);
    assert_eq!(
        (boxes[0].x0, boxes[0].y0, boxes[0].x1, boxes[0].y1),
        (8.0, 8.0, 24.0, 24.0)
    );
    assert_eq!(boxes[0].score, 0.9);
    let mut bad = detection_tensor();
    bad.values.pop();
    assert!(decode_detections(&bad, 640, 640, 0.35).is_err());
    let (labels, people) = people_instances(&Fake, &image, None).unwrap();
    assert_eq!(people.len(), 1);
    assert_eq!(people[0].id, 1);
    assert!(people[0].area > 0.0);
    assert_eq!(labels.get_pixel(16, 16)[0], 1);
    assert_eq!(labels.get_pixel(300, 300)[0], 0);
}

#[test]
fn components_keep_largest_first_and_drop_tiny_regions() {
    let mut binary = GrayImage::new(32, 24);
    for y in 2..10 {
        for x in 2..8 {
            binary.put_pixel(x, y, Luma([255]));
        }
    }
    for y in 16..19 {
        for x in 24..26 {
            binary.put_pixel(x, y, Luma([255]));
        }
    }
    let (labels, comps) = label_components(&binary, 32, 0.002).unwrap();
    assert_eq!(comps.len(), 2);
    assert!(comps[0].area > comps[1].area);
    assert_eq!(labels.get_pixel(3, 3)[0], 1);
    assert_eq!(labels.get_pixel(24, 17)[0], 2);
    assert_eq!(labels.get_pixel(0, 0)[0], 0);
    let (labels, comps) = label_components(&binary, 32, 0.01).unwrap();
    assert_eq!(comps.len(), 1);
    assert_eq!(labels.get_pixel(24, 17)[0], 0);
    for (label, mask) in labels.pixels().zip(binary.pixels()) {
        if mask[0] == 0 {
            assert_eq!(label[0], 0);
        }
    }
}

#[test]
fn dilation_protection_and_context_boxes() {
    let mut mask = GrayImage::new(21, 21);
    mask.put_pixel(10, 10, Luma([255]));
    assert_eq!(dilate(&mask, 5).pixels().filter(|p| p[0] > 0).count(), 25);
    assert_eq!(dilate(&mask, 11).pixels().filter(|p| p[0] > 0).count(), 121);
    let mut keep = mask.clone();
    keep.put_pixel(9, 10, Luma([255]));
    let out = protect(&dilate(&mask, 5), Some(&keep)).unwrap();
    assert_eq!(out.get_pixel(10, 10)[0], 0);
    assert_eq!(out.get_pixel(9, 10)[0], 0);
    assert_eq!(out.get_pixel(11, 10)[0], 255);
    assert_eq!(
        crop_box([90.0, 90.0, 110.0, 110.0], 200, 200, 64, &[1.0]).unwrap(),
        (68, 68, 132, 132)
    );
    assert_eq!(
        crop_box([0.0, 0.0, 10.0, 10.0], 40, 20, 512, &[1.0]).unwrap(),
        (0, 0, 40, 20)
    );
}

#[test]
fn missing_models_never_download_in_offline_tests() {
    let t = test_root();
    let mut root = Root::new(t.path());
    root.offline = true;
    let error = ensure_model(&root, "people", None).unwrap_err();
    assert!(error.to_string().contains("network is disabled"));
    assert!(!root.models().exists());
    assert!(ensure_model(&root, "unknown", None).is_err());
    std::fs::create_dir(root.models()).unwrap();
    let path = root.models().join("u2net_human_seg.onnx");
    std::fs::write(&path, b"local model").unwrap();
    assert_eq!(ensure_model(&root, "people", None).unwrap(), path);
}

#[test]
#[ignore = "manual: PHOTO_CODEX_TEST_MODELS points to downloaded ONNX files"]
fn real_people_model() {
    let t = test_root();
    let models = std::path::PathBuf::from(
        std::env::var_os("PHOTO_CODEX_TEST_MODELS").expect("PHOTO_CODEX_TEST_MODELS is required"),
    );
    std::fs::create_dir(t.path().join("models")).unwrap();
    std::fs::copy(
        models.join("u2net_human_seg.onnx"),
        t.path().join("models/u2net_human_seg.onnx"),
    )
    .unwrap();
    let mut root = Root::new(t.path());
    root.offline = true;
    let engine = pc_masks::runtime::OrtSegmenter::new(root);
    let image = DynamicImage::new_rgb8(64, 48);
    let mask = pc_masks::segment::people_mask(&engine, &image, None).unwrap();
    assert_eq!(mask.dimensions(), (64, 48));
}
