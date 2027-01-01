use std::{fs, path::Path};

use assert_cmd::Command;
use lumo_core::{locks::PhotoLocks, store::Root, testing::test_root};
use serde_json::Value;

fn cli(root: &Root) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lumo"));
    command.arg("--json").arg("--root").arg(root.base());
    command
}

fn json(root: &Root, args: &[&str]) -> Value {
    let output = cli(root).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn original(path: &Path) -> Vec<u8> {
    image::RgbImage::from_pixel(32, 24, image::Rgb([32, 64, 128]))
        .save(path)
        .unwrap();
    fs::read(path).unwrap()
}

#[test]
fn reference_round_trip_detects_changes_preserves_branches_and_never_mutates_source() {
    let t = test_root();
    let root = Root::new(t.path().join("library"));
    let source = t.path().join("Warm light.png");
    let bytes = original(&source);
    let status = json(
        &root,
        &["photos", "import", "--reference", source.to_str().unwrap()],
    );
    assert_eq!(status[0]["status"], "referenced");
    let pid = status[0]["photo_id"].as_str().unwrap();
    let meta = root.load_meta(pid).unwrap();
    let file = &meta.versions[0].file;
    assert_eq!(meta.extra["reference"]["bytes"], bytes.len());
    assert_eq!(
        meta.extra["reference"]["sha256"].as_str().unwrap().len(),
        64
    );
    assert_eq!(
        meta.extra["reference"]["path"],
        source.canonicalize().unwrap().to_str().unwrap()
    );
    assert!(!root.photo_dir(pid).unwrap().join(file).exists());

    // An external editor can scribble on its temporary input without damaging the original.
    let staged = root.version_input(pid, file).unwrap();
    let temporary = staged.path().to_owned();
    assert_eq!(image::image_dimensions(&temporary).unwrap(), (32, 24));
    fs::write(&temporary, b"tampered").unwrap();
    drop(staged);
    assert!(!temporary.exists());
    assert_eq!(fs::read(&source).unwrap(), bytes);

    let changes = json(
        &root,
        &[
            "tools",
            "apply",
            pid,
            "--ops",
            r#"{"adj":{"exposure":0.5}}"#,
        ],
    );
    assert_eq!(changes["current"], 1);
    let moved = t.path().join("moved.png");
    fs::rename(&source, &moved).unwrap();
    let err = root.version_image(pid, file).unwrap_err().to_string();
    assert!(err.contains("photos relink"), "{err}");
    // Existing edits stay available while the original is offline.
    let output = t.path().join("edited.png");
    json(
        &root,
        &[
            "export",
            pid,
            "--format",
            "png",
            "-o",
            output.to_str().unwrap(),
        ],
    );
    assert!(output.is_file());

    let mut wrong = bytes.clone();
    wrong[12] ^= 1;
    fs::write(&source, &wrong).unwrap();
    assert!(root
        .version_image(pid, file)
        .unwrap_err()
        .to_string()
        .contains("changed"));
    assert!(root.relink(&PhotoLocks::new(), pid, &source).is_err());
    let guard = PhotoLocks::new().try_lock(&root, pid).unwrap();
    assert!(matches!(
        root.relink(&PhotoLocks::new(), pid, &moved),
        Err(lumo_core::Error::Busy)
    ));
    drop(guard);
    let relinked = json(&root, &["photos", "relink", pid, moved.to_str().unwrap()]);
    assert_eq!(relinked["current"], 1);
    assert_eq!(relinked["versions"][1]["parent"], 0);
    assert_eq!(
        root.version_image(pid, file)
            .unwrap()
            .to_rgb8()
            .get_pixel(0, 0)
            .0,
        [32, 64, 128]
    );
    assert!(root.write_export(&moved, b"wrong", true).is_err());
    let alias = t.path().join("hard-link.png");
    fs::hard_link(&moved, &alias).unwrap();
    assert!(root.write_export(&alias, b"wrong", true).is_err());
    #[cfg(unix)]
    {
        let link = t.path().join("symbolic-link.png");
        std::os::unix::fs::symlink(&moved, &link).unwrap();
        assert!(root.write_export(&link, b"wrong", true).is_err());
    }
    json(&root, &["photos", "delete", pid]);
    assert!(!root.data().join(pid).exists());
    assert_eq!(fs::read(moved).unwrap(), bytes);
}

#[test]
fn standalone_cube_becomes_an_independent_local_style() {
    let t = test_root();
    let root = Root::new(t.path().join("library"));
    let path = t.path().join("Film.CUBE");
    fs::write(&path, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
    cli(&root)
        .args(["styles", "import-lut"])
        .arg(&path)
        .assert()
        .failure();
    assert_eq!(fs::read_dir(root.styles()).unwrap().count(), 0);

    let mut lut = lumo_imaging::color::Lut::identity(2).unwrap();
    for color in &mut lut.colors {
        color[0] = 1.0 - color[0];
    }
    lumo_imaging::color::write_cube(&path, &lut, "Film").unwrap();
    let style = json(&root, &["styles", "import-lut", path.to_str().unwrap()]);
    assert_eq!(style["status"], "ready");
    assert_eq!(style["kind"], "lut");
    assert_eq!(style["name"], "Film");
    fs::remove_file(&path).unwrap();

    let source = t.path().join("test.png");
    let bytes = original(&source);
    let pid = root.import_reference(&source).unwrap().unwrap();
    let sid = style["id"].as_str().unwrap();
    json(&root, &["styles", "apply", sid, &pid, "--from-original"]);
    let meta = root.load_meta(&pid).unwrap();
    let rendered = root
        .version_image(&pid, &meta.versions[1].file)
        .unwrap()
        .to_rgb8();
    assert_eq!(rendered.get_pixel(0, 0).0, [223, 64, 128]);
    assert_eq!(fs::read(source).unwrap(), bytes);
    assert!(root
        .import_reference(&root.photo_dir(&pid).unwrap().join(&meta.versions[1].file))
        .is_err());
}
