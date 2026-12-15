use assert_cmd::Command;
use ek_core::locks::PhotoLocks;
use ek_core::store::Root;
use ek_core::testing::{fixture_root, TestRoot};
use serde_json::Value;

const PID: &str = "a1b2c3d4e5f6";

fn cmd(t: &TestRoot) -> Command {
    let mut c = Command::cargo_bin("ekphrasis").unwrap();
    c.env_remove("EKPHRASIS_ROOT").arg("--root").arg(t.path());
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
    let disk: ek_core::meta::PhotoMeta =
        ek_core::meta::read_json(&t.path().join("data").join(PID).join("meta.json")).unwrap();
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
