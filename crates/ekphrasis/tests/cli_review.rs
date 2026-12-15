use assert_cmd::Command;
use ek_core::testing::{fixture_root, test_root, FIXTURE_PHOTOS};
use serde_json::{json, Value};
use std::path::Path;

fn command(root: &Path) -> Command {
    let mut cmd = Command::cargo_bin("ekphrasis").unwrap();
    cmd.env_remove("EKPHRASIS_ROOT").arg("--root").arg(root);
    cmd
}

fn json_output(cmd: &mut Command) -> Value {
    let result = cmd.assert().success();
    serde_json::from_slice(&result.get_output().stdout).unwrap()
}

#[test]
fn config_uses_absolute_paths_without_creating_a_library() {
    let scratch = test_root();
    let root = scratch.path().join("Photos \"2026\"");
    for client in ["claude-code", "cursor", "antigravity"] {
        let config = json_output(command(&root).args(["mcp", "config", client]));
        let server = &config["mcpServers"]["ekphrasis"];
        assert_eq!(server["args"], json!(["--root", root, "mcp"]));
        assert!(Path::new(server["command"].as_str().unwrap()).is_absolute());
        if client == "antigravity" {
            assert_eq!(server["disabled"], false);
        }
    }
    let config = command(&root)
        .args(["mcp", "config", "codex"])
        .assert()
        .success();
    let toml = std::str::from_utf8(&config.get_output().stdout).unwrap();
    assert!(toml.starts_with("[mcp_servers.ekphrasis]\ncommand = \""));
    assert!(toml.contains(&format!("args = {}", json!(["--root", root, "mcp"]))));
    assert!(!root.exists());
}

#[test]
fn diagnostics_and_grid_preserve_the_selected_versions() {
    let t = fixture_root();
    let id = FIXTURE_PHOTOS[0];
    let meta = t.path().join("data").join(id).join("meta.json");
    let before = std::fs::read(&meta).unwrap();
    let diagnostics =
        json_output(command(t.path()).args(["--json", "analyze-photo", id, "--version", "0"]));
    assert_eq!(diagnostics["version"], 0);
    assert_eq!(diagnostics["histogram"].as_array().unwrap().len(), 16);
    let output = t.path().join("grid.jpg");
    let mut cmd = command(t.path());
    cmd.args([
        "--json",
        "contact-sheet",
        &format!("{id}@0"),
        id,
        "--columns",
        "1",
        "-o",
    ])
    .arg(&output);
    let sheet = json_output(&mut cmd);
    assert_eq!(
        sheet["frames"],
        json!([{"id":id,"version":0},{"id":id,"version":3}])
    );
    let (w, h) = image::image_dimensions(&output).unwrap();
    assert!(h > w);
    let jpeg = std::fs::read(&output).unwrap();
    cmd.assert().failure();
    assert_eq!(std::fs::read(&output).unwrap(), jpeg);
    let invalid = t.path().join("invalid.jpg");
    command(t.path())
        .args(["contact-sheet", &format!("{id}@bad"), "-o"])
        .arg(&invalid)
        .assert()
        .failure();
    assert!(!invalid.exists());
    assert_eq!(std::fs::read(meta).unwrap(), before);
}
