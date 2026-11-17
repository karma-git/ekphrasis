use assert_cmd::Command;
use pc_core::testing::{fixture_root, TestRoot};
use serde_json::Value;
fn command(t: &TestRoot) -> Command {
    let mut c = Command::cargo_bin("photo-codex").unwrap();
    c.env("PHOTO_CODEX_PYTHON", "/missing/python")
        .arg("--root")
        .arg(t.path())
        .arg("--json");
    c
}
fn json(t: &TestRoot, args: &[&str]) -> Value {
    let result = command(t).args(args).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn styles_list_show_create_and_compile_without_pillow() {
    let t = fixture_root();
    assert_eq!(json(&t, &["styles", "list"]).as_array().unwrap().len(), 1);
    assert_eq!(
        json(&t, &["styles", "show", "5c4b3a2f1e0d"])["kind"],
        "generative"
    );
    let created = json(
        &t,
        &[
            "styles",
            "create",
            "--from-photo",
            "a1b2c3d4e5f6",
            "--name",
            "Warm",
        ],
    );
    assert_eq!(created["status"], "ready");
    assert_eq!(created["steps"].as_array().unwrap().len(), 2);
    let sid = created["id"].as_str().unwrap();
    assert_eq!(json(&t, &["styles", "compile", sid])["kind"], "generative");
    let input = t.path().join("steps.txt");
    std::fs::write(&input, "warm\nfilm\n").unwrap();
    let out = command(&t)
        .args(["styles", "create", "--name", "Text", "--text"])
        .arg(input)
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn styles_apply_lut_creates_version_from_original() {
    let t = fixture_root();
    let root = pc_core::store::Root::new(t.path());
    let sid = "5c4b3a2f1e0d";
    let mut style = root.load_style(sid).unwrap();
    style.kind = Some("lut".into());
    root.save_style(&style).unwrap();
    pc_imaging::color::write_cube(
        &root.style_dir(sid).unwrap().join("style.cube"),
        &pc_imaging::color::Lut::identity(3).unwrap(),
        "identity",
    )
    .unwrap();
    let batch = json(
        &t,
        &["styles", "apply", sid, "a1b2c3d4e5f6", "--from-original"],
    );
    assert_eq!(batch["items"][0]["status"], "done");
    assert_eq!(
        root.load_meta("a1b2c3d4e5f6")
            .unwrap()
            .versions
            .last()
            .unwrap()
            .parent,
        Some(0)
    );
}
