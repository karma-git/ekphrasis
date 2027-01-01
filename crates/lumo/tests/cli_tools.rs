use assert_cmd::Command;
use lumo_core::locks::PhotoLocks;
use lumo_core::store::Root;
use lumo_core::testing::{fixture_root, TestRoot};
use serde_json::Value;

const PID: &str = "a1b2c3d4e5f6";

fn cmd(t: &TestRoot) -> Command {
    let mut c = Command::cargo_bin("lumo").unwrap();
    c.env_remove("LUMO_ROOT").arg("--root").arg(t.path());
    c
}

#[test]
fn tools_create_branch_and_preserve_python_metadata() {
    let t = fixture_root();
    let out = cmd(&t)
        .args([
            "--json",
            "tools",
            "apply",
            PID,
            "--from",
            "2",
            "--ops",
            r#"{"rotate":90,"adj":{"contrast":20}}"#,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(meta["current"], 4);
    let v = &meta["versions"][4];
    assert_eq!(v["parent"], 2);
    assert_eq!(v["mode"], "tools");
    assert_eq!(v["ops"]["rotate"], 90.0);
    assert_eq!(v["recipe"]["ops"][0]["op"], "rotate");
    assert_eq!(v["recipe"]["ops"][1]["contrast"], 20.0);
    assert_eq!(v["reply"], "Готово локально, без Codex");
    assert!(v["prompt"].as_str().unwrap().starts_with("Ручная правка:"));
    let path = t.path().join("data").join(PID).join("v4.png");
    assert!(image_dimensions(&path).0 > 0);
    // Standard JSON written by Rust is readable by the Python-side fixture schema.
    let disk: lumo_core::meta::PhotoMeta =
        lumo_core::meta::read_json(&t.path().join("data").join(PID).join("meta.json")).unwrap();
    assert_eq!(disk.current, 4);
    assert_eq!(disk.versions.len(), 5);
    let before = std::fs::read(t.path().join("data").join(PID).join("meta.json")).unwrap();
    cmd(&t)
        .args(["tools", "apply", PID, "--ops", "{}"])
        .assert()
        .success();
    assert_eq!(
        std::fs::read(t.path().join("data").join(PID).join("meta.json")).unwrap(),
        before
    );
}

fn image_dimensions(path: &std::path::Path) -> (u32, u32) {
    // Decode via the imaging crate's shared image dependency in this test.
    image::image_dimensions(path).unwrap()
}

#[test]
fn auto_and_smartcrop_create_versions_and_bad_input_is_refused() {
    let t = fixture_root();
    for args in [
        vec!["tools", "auto", PID],
        vec!["tools", "smartcrop", PID, "--aspect", "4:5"],
    ] {
        let out = cmd(&t).arg("--json").args(args).output().unwrap();
        assert!(out.status.success());
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(value.is_object());
    }
    assert_eq!(Root::new(t.path()).load_meta(PID).unwrap().current, 5);
    for aspect in ["0:1", "4:0", "NaN:5", "4", "-4:5"] {
        cmd(&t)
            .args(["tools", "smartcrop", PID, "--aspect", aspect])
            .assert()
            .failure();
    }
    cmd(&t)
        .args(["tools", "apply", PID, "--ops", "["])
        .assert()
        .failure();
    cmd(&t)
        .args([
            "tools",
            "apply",
            PID,
            "--from",
            "99",
            "--ops",
            r#"{"rotate":90}"#,
        ])
        .assert()
        .failure();
}

#[test]
fn busy_and_conflicting_output_do_not_change_data() {
    let t = fixture_root();
    let root = Root::new(t.path());
    let locks = PhotoLocks::new();
    let _guard = locks.try_lock(&root, PID).unwrap();
    cmd(&t)
        .args(["tools", "apply", PID, "--ops", r#"{"rotate":90}"#])
        .assert()
        .code(3);
    assert_eq!(root.load_meta(PID).unwrap().current, 3);
    let path = t.path().join("data").join(PID).join("v1.png");
    let bytes = std::fs::read(&path).unwrap();
    cmd(&t)
        .args(["export", PID, "--format", "png", "-o"])
        .arg(&path)
        .assert()
        .failure();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn exports_each_format_without_creating_versions() {
    let t = fixture_root();
    for format in ["jpeg", "webp", "png"] {
        let path = t.path().join(format!("out.{format}"));
        let out = cmd(&t)
            .args([
                "--json",
                "export",
                PID,
                "--version",
                "2",
                "--format",
                format,
                "--max-side",
                "16",
                "-o",
            ])
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["version"], 2);
        assert!(std::path::Path::new(value["path"].as_str().unwrap()).is_absolute());
        let (w, h) = image_dimensions(&path);
        assert!(w <= 16 && h <= 16);
    }
    assert_eq!(Root::new(t.path()).load_meta(PID).unwrap().current, 3);
}

#[test]
fn rerender_branches_from_the_saved_parent_and_accepts_replacement_ops() {
    let t = fixture_root();
    let dir = t.path().join("data").join(PID);
    let original = image::open(dir.join("v2.png")).unwrap();
    let recipe = r#"{"version":3,"ops":[{"op":"bw"},{"op":"clarity","amount":0.3}]}"#;
    cmd(&t)
        .args(["tools", "apply", PID, "--from", "2", "--ops", recipe])
        .assert()
        .success();
    let first = std::fs::read(dir.join("v4.png")).unwrap();
    cmd(&t)
        .args(["tools", "rerender", PID, "--version", "4"])
        .assert()
        .success();
    assert_eq!(first, std::fs::read(dir.join("v5.png")).unwrap());
    // Replacing a monochrome grade with an identity op must recover the base's color.
    cmd(&t)
        .args([
            "tools",
            "rerender",
            PID,
            "--version",
            "5",
            "--ops",
            r#"{"ops":[{"op":"adjust"}]}"#,
        ])
        .assert()
        .success();
    assert_eq!(
        image::open(dir.join("v6.png")).unwrap().to_rgb8(),
        original.to_rgb8()
    );
    assert_eq!(first, std::fs::read(dir.join("v4.png")).unwrap());
    let root = Root::new(t.path());
    let history = root.load_meta(PID).unwrap();
    for version in &history.versions[4..] {
        assert_eq!(version.parent, Some(2));
        assert_eq!(version.extra["recipe"]["version"], 3);
    }
    assert_eq!(history.versions[4].extra["recipe"]["ops"][0]["op"], "bw");
    assert_eq!(
        history.versions[6].extra["recipe"]["ops"][0]["op"],
        "adjust"
    );
    for args in [
        vec!["tools", "rerender", PID, "--version", "0"],
        vec![
            "tools",
            "rerender",
            PID,
            "--version",
            "5",
            "--ops",
            r#"{"ops":[{"op":"nope"}]}"#,
        ],
    ] {
        cmd(&t).args(args).assert().failure();
    }
    assert_eq!(root.load_meta(PID).unwrap(), history);
    assert!(!dir.join("v7.png").exists());
}

#[test]
fn edited_photo_exports_keep_normalized_exif_unless_stripped_and_always_tag_srgb() {
    use image::{
        codecs::png::PngEncoder, metadata::Orientation, ImageDecoder, ImageEncoder, ImageReader,
    };
    use std::io::Cursor;
    let t = fixture_root();
    let root = Root::new(t.path());

    // Little-endian TIFF. Camera Make at offset 38 and orientation 6.
    // The odd payload size exercises WebP's required padding.
    let mut exif = b"II*\0\x08\0\0\0\x02\0\x0f\x01\x02\0\x07\0\0\0\x26\0\0\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0Camera\0".to_vec();
    let mut buf = Vec::new();
    let mut encoder = PngEncoder::new(&mut buf);
    encoder.set_exif_metadata(exif.clone()).unwrap();
    encoder
        .write_image(&[50; 12 * 8 * 4], 12, 8, image::ExtendedColorType::Rgba8)
        .unwrap();
    let pid = root
        .import_upload(buf.as_slice(), Some("camera.png"))
        .unwrap()
        .unwrap();
    assert_eq!(root.load_meta(&pid).unwrap().size, (8, 12));
    assert_eq!(
        Orientation::remove_from_exif_chunk(&mut exif),
        Some(Orientation::Rotate90)
    );
    assert_eq!(root.photo_exif(&pid).unwrap().as_ref(), Some(&exif));
    cmd(&t)
        .args(["tools", "apply", &pid, "--ops", r#"{"flip_h":true}"#])
        .assert()
        .success();
    let before = root.load_meta(&pid).unwrap();
    assert_eq!(before.current, 1);
    for format in ["jpeg", "webp", "png"] {
        for strip in [false, true] {
            let path = t.path().join(format!("out-{strip}.{format}"));
            let mut export = cmd(&t);
            export
                .args(["export", &pid, "--format", format, "--max-side", "6", "-o"])
                .arg(&path);
            if strip {
                export.arg("--strip-metadata");
            }
            export.assert().success();
            let bytes = std::fs::read(path).unwrap();
            let mut d = ImageReader::new(Cursor::new(&bytes))
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            assert_eq!(d.dimensions(), (4, 6));
            let icc = d.icc_profile().unwrap().unwrap();
            assert_eq!(&icc[36..40], b"acsp");
            let expected = lumo_core::upload::srgb_profile().unwrap();
            // The profile creation timestamp in bytes 24..36 can vary between processes.
            assert_eq!(icc[36..], expected[36..]);
            assert_eq!(
                d.exif_metadata().unwrap().as_ref(),
                (!strip).then_some(&exif)
            );
            let reimported = lumo_core::upload::decode_for_import(&bytes, 24).unwrap();
            assert_eq!(reimported.exif.as_ref(), (!strip).then_some(&exif));
            if format != "jpeg" {
                assert_eq!(reimported.image.to_rgba8().get_pixel(0, 0)[3], 50);
            }
        }
    }
    assert_eq!(root.load_meta(&pid).unwrap(), before);
    assert_eq!(root.photo_exif(&pid).unwrap(), Some(exif));
}
