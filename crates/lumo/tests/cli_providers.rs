//! Exercise the real CLI against a local, single-request vision server.
use lumo_core::testing::{fixture_root, TestRoot, FIXTURE_PHOTOS};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

fn cli(t: &TestRoot) -> Command {
    let mut cmd = Command::new(assert_cmd::cargo::cargo_bin("lumo"));
    cmd.arg("--root")
        .arg(t.path())
        .arg("--json")
        .env("PATH", "")
        .env("LUMO_VISION_PROVIDER", "openai-compatible")
        .env("LUMO_VISION_MODEL", "fake-vlm")
        .env("LUMO_IMAGE_PROVIDER", "off")
        .env_remove("LUMO_IMAGE_EDITS")
        .env_remove("EKPHRASIS_IMAGE_EDITS")
        .env_remove("LUMO_COMPATIBLE_API_KEY")
        .env(
            "EKPHRASIS_COMPATIBLE_API_KEY",
            "never-send-to-a-new-endpoint",
        )
        .env("OPENAI_API_KEY", "never-forward-this");
    cmd
}

fn serve(t: &TestRoot, args: &[&str], status: u16, reply: &str) -> (Output, Value) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let body = json!({"choices":[{"message":{"content":reply}}]}).to_string();
    let mock = thread::spawn(move || {
        let start = Instant::now();
        let mut stream = loop {
            if let Ok((s, _)) = listener.accept() {
                break s;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "no API request");
            thread::sleep(Duration::from_millis(10));
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut length = 0;
        let mut headers = String::new();
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                length = size.trim().parse().unwrap();
            }
            headers.push_str(&line);
        }
        let mut payload = vec![0; length];
        reader.read_exact(&mut payload).unwrap();
        write!(stream, "HTTP/1.1 {status} mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        assert!(headers.starts_with("POST /v1/chat/completions "));
        assert!(!headers.to_lowercase().contains("authorization:"));
        serde_json::from_slice::<Value>(&payload).unwrap()
    });
    let output = cli(t)
        .env("LUMO_OPENAI_BASE_URL", format!("http://{address}/v1/"))
        .args(args)
        .output()
        .unwrap();
    (output, mock.join().unwrap())
}

#[test]
fn vision_edits_render_locally_and_compile_reusable_styles_without_codex() {
    let t = fixture_root();
    let pid = FIXTURE_PHOTOS[0];
    let reply = r#"{"summary":"Warm","ops":[{"op":"adjust","temperature":20}]}"#;
    let (out, body) = serve(&t, &["edit", pid, "warmer", "--from", "0"], 200, reply);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(meta["versions"][4]["parent"], 0);
    assert_eq!(meta["versions"][4]["recipe"]["ops"][0]["op"], "adjust");
    assert_eq!(meta["versions"][4]["reply"], "Warm");
    assert_eq!(body["model"], "fake-vlm");
    let parts = &body["messages"][0]["content"];
    assert!(parts[0]["image_url"]["url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    assert!(parts[1]["text"].as_str().unwrap().contains("warmer"));
    assert!(!body.to_string().contains(t.path().to_str().unwrap()));
    assert!(image::open(t.path().join("data").join(pid).join("v4.png")).is_ok());
    let (out, _) = serve(
        &t,
        &["styles", "create", "--name", "warm", "--from-photo", pid],
        200,
        reply,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let style: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(style["kind"], "script");
    assert_eq!(style["status"], "ready");
}

#[test]
fn malformed_or_refused_responses_create_no_versions_and_redact_errors() {
    let t = fixture_root();
    let dir = t.path().join("data").join(FIXTURE_PHOTOS[0]);
    let original = std::fs::read(dir.join("meta.json")).unwrap();
    for (status, reply) in [
        (200, "unusable"),
        (200, r#"{"ops":[{"op":"lut","file":"x.cube"}]}"#),
        (401, "secret diagnostic"),
    ] {
        let (out, _) = serve(&t, &["edit", FIXTURE_PHOTOS[0], "warm"], status, reply);
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("secret diagnostic"));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("secret diagnostic"));
        assert!(!dir.join("v4.png").exists());
        assert_eq!(std::fs::read(dir.join("meta.json")).unwrap(), original);
    }
}

#[test]
fn diagnostics_report_separate_roles_and_keep_local_commands_available() {
    let t = fixture_root();
    let out = cli(&t)
        .env("LUMO_VISION_PROVIDER", "ollama")
        .arg("doctor")
        .output()
        .unwrap();
    assert!(out.status.success());
    let checks: Value = serde_json::from_slice(&out.stdout).unwrap();
    let flags = &checks
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "capabilities")
        .unwrap()["flags"];
    assert_eq!(flags["supports_recipes"], true);
    assert_eq!(flags["supports_captions"], true);
    assert_eq!(flags["supports_image_gen"], false);
    assert_eq!(flags["supports_qa"], true);
    for unavailable in ["antigravity", "unknown", "off"] {
        let error = cli(&t)
            .env("LUMO_VISION_PROVIDER", unavailable)
            .args(["edit", FIXTURE_PHOTOS[0], "test"])
            .output()
            .unwrap();
        assert!(!error.status.success());
        assert!(!String::from_utf8_lossy(&error.stderr).contains("codex CLI"));
        let local = cli(&t)
            .env("LUMO_VISION_PROVIDER", unavailable)
            .args(["photos", "list"])
            .output()
            .unwrap();
        assert!(local.status.success());
    }
}
