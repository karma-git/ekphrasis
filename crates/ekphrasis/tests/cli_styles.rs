#![cfg(unix)]
use assert_cmd::Command;
use ek_core::testing::{fixture_root, TestRoot};
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;

/// A fake `codex` that writes a recipe and tests it with the `style-render` command from the prompt.
fn fake_codex(t: &TestRoot) {
    let bin = t.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = bin.join("codex");
    std::fs::write(
        &path,
        r#"#!/bin/sh
/bin/cat >prompt.txt
/bin/echo '{"version":2,"kind":"script","brief":"warm","summary":"Тёплый","ops":[{"op":"adjust","temperature":40},{"op":"vignette","amount":-0.3}]}' >style.json
render=$(/usr/bin/grep -o '[^`]*style-render style.json [^`]*' prompt.txt)
/bin/sh -c "$render" >render.txt || exit 9
echo '{"type":"item.completed","item":{"type":"agent_message","text":"Тёплый"}}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn command(t: &TestRoot) -> Command {
    command_at(t, std::path::Path::new(env!("CARGO_BIN_EXE_ekphrasis")))
}

fn command_at(t: &TestRoot, exe: &std::path::Path) -> Command {
    let mut c = Command::new(exe);
    let path = std::env::join_paths(std::iter::once(t.path().join("bin")).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .unwrap();
    c.env("PATH", path)
        .env("OPENAI_API_KEY", "fake-test-key")
        .env_remove("EKPHRASIS_ROOT")
        .arg("--root")
        .arg(t.path())
        .arg("--json");
    c
}

#[test]
fn moved_gui_compiles_style_with_sibling_renderer() {
    let t = fixture_root();
    fake_codex(&t);
    // Exercise the same current_exe() path as the GUI without a window server.
    let bin = t.path().join("Sam's $Photos/Ekphrasis.app/Contents/MacOS");
    std::fs::create_dir_all(&bin).unwrap();
    let binary = env!("CARGO_BIN_EXE_ekphrasis");
    let gui = bin.join("ekphrasis-mac");
    std::fs::copy(binary, &gui).unwrap();
    let check = command_at(&t, &gui).arg("doctor").output().unwrap();
    let checks: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert!(checks.as_array().unwrap().iter().any(|c| {
        c["name"] == "renderer"
            && c["ok"] == false
            && c["detail"].as_str().unwrap().contains("ekphrasis")
    }));

    std::fs::copy(binary, bin.join("ekphrasis")).unwrap();
    let out = command_at(&t, &gui)
        .args([
            "styles",
            "create",
            "--from-photo",
            "a1b2c3d4e5f6",
            "--name",
            "Warm",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let style: Value = serde_json::from_slice(&out.stdout).unwrap();
    let dir = t.path().join("styles").join(style["id"].as_str().unwrap());
    assert_eq!(style["kind"], "script");
    assert!(std::fs::read_to_string(dir.join("render.txt"))
        .unwrap()
        .contains("MAE"));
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
fn styles_list_show_create_and_compile_recipe() {
    let t = fixture_root();
    fake_codex(&t);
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
    assert_eq!(created["kind"], "script");
    assert_eq!(created["lut"]["partial"], true);
    let sid = created["id"].as_str().unwrap();
    let dir = t.path().join("styles").join(sid);
    assert!(std::fs::read_to_string(dir.join("render.txt"))
        .unwrap()
        .contains("MAE"));
    assert!(!std::fs::read_to_string(dir.join("prompt.txt"))
        .unwrap()
        .contains("style.py"));
    assert!(dir.join("style_test.png").is_file());
    let compiled = json(&t, &["styles", "compile", sid]);
    assert_eq!(compiled["kind"], "script");
    let batch = json(&t, &["styles", "apply", sid, "0f1e2d3c4b5a"]);
    assert_eq!(batch["items"][0]["status"], "done");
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
    let root = ek_core::store::Root::new(t.path());
    let sid = "5c4b3a2f1e0d";
    let mut style = root.load_style(sid).unwrap();
    style.kind = Some("lut".into());
    root.save_style(&style).unwrap();
    ek_imaging::color::write_cube(
        &root.style_dir(sid).unwrap().join("style.cube"),
        &ek_imaging::color::Lut::identity(3).unwrap(),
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
