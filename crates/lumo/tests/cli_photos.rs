//! `photos` commands and exit codes against a copy of the Python-written fixtures (task 7).

use assert_cmd::Command;
use lumo_core::locks::PhotoLocks;
use lumo_core::store::Root;
use lumo_core::testing::{fixture_root, TestRoot};
use serde_json::Value;

fn cmd(t: &TestRoot) -> Command {
    let mut c = Command::cargo_bin("lumo").unwrap();
    c.env_remove("LUMO_ROOT").arg("--root").arg(t.path());
    c
}

fn json(t: &TestRoot, args: &[&str]) -> Value {
    let out = cmd(t).arg("--json").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn list_and_show_read_python_data() {
    let t = fixture_root();
    let list = json(&t, &["photos", "list"]);
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["9a8b7c6d5e4f", "0f1e2d3c4b5a", "a1b2c3d4e5f6"]);
    assert_eq!(list[2]["versions"], 4);

    let show = json(&t, &["photos", "show", "0f1e2d3c4b5a"]);
    assert_eq!(show["versions"][1]["ops"]["rotate"], 90.0);

    let text = cmd(&t)
        .args(["photos", "show", "a1b2c3d4e5f6"])
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("* v3 ← v1  v3.png  добавь зерно"), "{text}");
}

#[test]
fn import_reports_each_file() {
    let t = fixture_root();
    let good = t.path().join("data/a1b2c3d4e5f6/v1.png");
    let bad = t.path().join("bad.png");
    std::fs::write(&bad, b"nope").unwrap();
    let out = cmd(&t)
        .args(["--json", "photos", "import"])
        .arg(&good)
        .arg(&bad)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let results: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(results[0]["status"], "uploaded");
    assert_eq!(results[1]["status"], "invalid");
    assert_eq!(json(&t, &["photos", "list"]).as_array().unwrap().len(), 4);

    let only_bad = cmd(&t)
        .args(["photos", "import"])
        .arg(&bad)
        .output()
        .unwrap();
    assert_eq!(only_bad.status.code(), Some(1));
}

#[test]
fn exit_codes() {
    let t = fixture_root();
    let missing = cmd(&t)
        .args(["photos", "show", "ffffffffffff"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
    let usage = cmd(&t).args(["photos", "frobnicate"]).output().unwrap();
    assert_eq!(usage.status.code(), Some(2));

    // another process (this test) holds the photo
    let locks = PhotoLocks::new();
    let guard = locks
        .try_lock(&Root::new(t.path()), "a1b2c3d4e5f6")
        .unwrap();
    let busy = cmd(&t)
        .args(["photos", "delete", "a1b2c3d4e5f6"])
        .output()
        .unwrap();
    assert_eq!(busy.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&busy.stderr).contains("Фото сейчас обрабатывается"));
    drop(guard);

    let deleted = json(&t, &["photos", "delete", "a1b2c3d4e5f6"]);
    assert_eq!(deleted["deleted"], "a1b2c3d4e5f6");
    assert!(!t.path().join("data/a1b2c3d4e5f6").exists());
}

#[test]
fn doctor_reports_checks() {
    let t = fixture_root();
    let existing = t.path().join("data/.doctor-probe");
    std::fs::write(&existing, b"keep").unwrap();
    let out = cmd(&t).args(["--json", "doctor"]).output().unwrap();
    assert_eq!(std::fs::read(existing).unwrap(), b"keep");
    let checks: Value = serde_json::from_slice(&out.stdout).unwrap();
    let names: Vec<&str> = checks
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "codex",
            "renderer",
            "vision",
            "images",
            "capabilities",
            "detector",
            "people",
            "subject",
            "lama",
            "data"
        ]
    );
    assert_eq!(checks[1]["ok"], true);
    let data = checks
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "data")
        .unwrap();
    assert_eq!(data["ok"], true);
}
