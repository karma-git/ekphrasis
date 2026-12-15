#![cfg(unix)]
use assert_cmd::Command;
use ek_core::store::Root;
use ek_core::testing::{fixture_root, TestRoot};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

const PID: &str = "a1b2c3d4e5f6";

fn fake(t: &TestRoot, body: &str) {
    let bin = t.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let path = bin.join("codex");
    std::fs::write(
        &path,
        format!("#!/bin/sh\n/bin/cat >prompt.txt\nprintf '%s\\n' \"$@\" >args.txt\n{body}\n"),
    )
    .unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn raw_cmd(t: &TestRoot) -> std::process::Command {
    let mut c = std::process::Command::new(assert_cmd::cargo::cargo_bin("ekphrasis"));
    let path = std::env::join_paths(std::iter::once(t.path().join("bin")).chain(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
    ))
    .unwrap();
    c.env("PATH", path)
        .env("OPENAI_API_KEY", "fake-test-key")
        .env_remove("EKPHRASIS_ROOT")
        .arg("--root")
        .arg(t.path());
    c
}

fn cmd(t: &TestRoot) -> Command {
    Command::from_std(raw_cmd(t))
}

#[test]
fn edit_uses_only_selected_branch_and_logs_to_stderr() {
    let t = fixture_root();
    // An abandoned scratch recipe must not be attributed to this run.
    std::fs::write(
        t.path().join("data").join(PID).join("_recipe.json"),
        r#"{"ops":[{"op":"bw"}]}"#,
    )
    .unwrap();
    fake(
        &t,
        r#"
if [ "${OPENAI_API_KEY+x}" = x ]; then exit 42; fi
/bin/cp v2.png v4.png
echo '{"type":"item.completed","item":{"type":"agent_message","text":"Готово"}}'
"#,
    );
    let out = cmd(&t)
        .args([
            "--json",
            "edit",
            PID,
            "новая правка",
            "--from",
            "2",
            "--model",
            "test-model",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(meta["versions"][4]["parent"], 2);
    assert!(meta["versions"][4].get("recipe").is_none());
    assert_eq!(meta["current"], 4);
    assert!(String::from_utf8_lossy(&out.stderr).contains("💬 Готово"));
    let dir = t.path().join("data").join(PID);
    let prompt = std::fs::read_to_string(dir.join("prompt.txt")).unwrap();
    assert!(prompt.contains("- убери людей"));
    assert!(!prompt.contains("- добавь зерно"));
    assert!(!prompt.contains("- сделай теплее"));
    // The real binary offers itself as the recipe renderer instead of Python.
    assert!(prompt.contains("style-render _recipe.json v2.png v4.png`"));
    assert!(!prompt.to_lowercase().contains("pillow"));
    assert!(std::fs::read_to_string(dir.join("args.txt"))
        .unwrap()
        .contains("-m\ntest-model"));
}

#[test]
fn precise_edit_renders_a_recipe_with_the_binary_from_the_prompt() {
    let t = fixture_root();
    fake(
        &t,
        r#"
echo '{"ops":[{"op":"straighten","degrees":3},{"op":"crop","x":0.1,"y":0.1,"w":0.5,"h":0.5},{"op":"adjust","exposure":0.3}]}' >_recipe.json
render=$(/usr/bin/grep -o '[^`]*style-render _recipe.json [^`]*' prompt.txt)
/bin/sh -c "$render" || exit 9
echo '{"type":"item.completed","item":{"type":"agent_message","text":"Выровнял и обрезал"}}'
"#,
    );
    let out = cmd(&t)
        .args(["--json", "edit", PID, "выровняй горизонт и обрежь"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let dir = t.path().join("data").join(PID);
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(meta["versions"][4]["recipe"]["ops"][0]["op"], "straighten");
    let before = image::open(dir.join("v3.png")).unwrap();
    let after = image::open(dir.join("v4.png")).unwrap();
    assert!(after.width() < before.width() / 2 + 1 && after.height() < before.height() / 2 + 1);
    assert!(
        !dir.join("_recipe.json").exists(),
        "scratch recipe must be removed"
    );
}

#[test]
fn failure_removes_partial_output_and_keeps_metadata() {
    let t = fixture_root();
    fake(&t, "echo partial >v4.png\nexit 7");
    cmd(&t).args(["edit", PID, "запрос"]).assert().code(1);
    let root = Root::new(t.path());
    assert_eq!(root.load_meta(PID).unwrap().current, 3);
    assert!(!root.photo_dir(PID).unwrap().join("v4.png").exists());
}

#[test]
fn sigint_kills_codex_and_creates_no_version() {
    let t = fixture_root();
    fake(&t, "echo partial >v4.png\necho ready >ready\n/bin/sleep 30");
    let mut command = raw_cmd(&t);
    command.args(["edit", PID, "запрос"]);
    command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = command.spawn().unwrap();
    let dir = t.path().join("data").join(PID);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !dir.join("ready").exists() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("fake Codex did not start");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    unsafe {
        libc::kill(child.id() as i32, libc::SIGINT);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(130));
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("CLI did not stop after SIGINT");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(Root::new(t.path()).load_meta(PID).unwrap().current, 3);
    assert!(!dir.join("v4.png").exists());
}
