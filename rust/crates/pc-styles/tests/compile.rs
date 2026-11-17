#![cfg(unix)]
use pc_codex::python::Python;
use pc_codex::runner::{CodexRun, CodexRunner, Log, Request, RunFuture};
use pc_core::store::Root;
use pc_core::testing::{fixture_root, TestRoot};
use pc_styles::service::{Settings, Styles};
use std::os::unix::fs::PermissionsExt;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio_util::sync::CancellationToken;

struct Fake {
    kind: &'static str,
    exit: i32,
    calls: AtomicUsize,
}
impl CodexRunner for Fake {
    fn run<'a>(
        &'a self,
        request: Request,
        _cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(log) = log {
                log("compile fake");
            }
            if self.kind == "script" {
                std::fs::write(request.workdir.join("style.py"), "# fake script")?;
            }
            if self.kind == "bad-json" {
                std::fs::write(request.workdir.join("style.json"), "broken")?;
            } else {
                std::fs::write(
                    request.workdir.join("style.json"),
                    serde_json::json!({"kind":self.kind,"brief":"look","summary":"ready"})
                        .to_string(),
                )?;
            }
            Ok(CodexRun {
                thread_id: None,
                last_message: "compiled".into(),
                returncode: Some(self.exit),
                started: std::time::SystemTime::now(),
                log: vec![],
            })
        })
    }
}
fn python(t: &TestRoot, ok: bool) -> Python {
    let path = t.path().join("fake-python");
    std::fs::write(
        &path,
        if ok {
            "#!/bin/sh\n/bin/cp \"$3\" \"$4\"\n"
        } else {
            "#!/bin/sh\nexit 1\n"
        },
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Python {
        path,
        has_pillow: true,
    }
}
fn runner(kind: &'static str, exit: i32) -> Arc<Fake> {
    Arc::new(Fake {
        kind,
        exit,
        calls: AtomicUsize::new(0),
    })
}

#[test]
fn styles_created_from_text_and_selected_photo_branch() {
    let t = fixture_root();
    let engine = Styles::new(Root::new(t.path()), runner("generative", 0), None);
    let photo = engine.create_photo(" Warm ", "a1b2c3d4e5f6").unwrap();
    assert_eq!(photo.name, "Warm");
    assert_eq!(photo.steps, ["сделай теплее", "добавь зерно"]);
    assert_eq!(photo.extra["source"]["version"], 3);
    assert_eq!(Settings::from_style(&photo).qa_threshold, 7);
    let dir = engine.root.style_dir(&photo.id).unwrap();
    assert!(dir.join(photo.ref_before.unwrap()).is_file());
    assert!(dir.join("ref_after.png").is_file());
    let text = engine.create_text("Text", " one\n\n two ").unwrap();
    assert_eq!(text.steps, ["one", "two"]);
    assert!(engine
        .root
        .style_dir(&text.id)
        .unwrap()
        .join("sample.png")
        .is_file());
    assert!(engine.create_text("Text", " \n ").is_err());
}

#[tokio::test]
async fn missing_pillow_selects_generative_without_codex() {
    let t = fixture_root();
    let fake = runner("script", 1);
    let engine = Styles::new(Root::new(t.path()), fake.clone(), None);
    let style = engine.create_text("Text", "warm").unwrap();
    let style = engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(style.status, "ready");
    assert_eq!(style.kind.as_deref(), Some("generative"));
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    assert!(engine.set_kind(&style.id, "script").is_err());
}

#[tokio::test]
async fn script_is_checked_and_baked_into_lut() {
    let t = fixture_root();
    let py = python(&t, true);
    let engine = Styles::new(Root::new(t.path()), runner("script", 0), Some(py));
    let style = engine.create_photo("Warm", "0f1e2d3c4b5a").unwrap();
    let style = engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(style.kind.as_deref(), Some("script"));
    assert_eq!(style.extra["lut"]["ok"], true);
    assert_eq!(style.extra["lut"]["size"], 17);
    let dir = engine.root.style_dir(&style.id).unwrap();
    assert!(dir.join("style_test.png").is_file());
    assert!(dir.join("style.cube").is_file());
    assert!(!dir.join("_lut_chart.png").exists());
    assert_eq!(
        engine.set_kind(&style.id, "lut").unwrap().kind.as_deref(),
        Some("lut")
    );
    assert_eq!(
        engine
            .set_kind(&style.id, "generative")
            .unwrap()
            .kind
            .as_deref(),
        Some("generative")
    );
}

#[tokio::test]
async fn broken_script_and_invalid_json_fall_back_to_generative() {
    for kind in ["script", "bad-json", "generative"] {
        let t = fixture_root();
        let py = python(&t, false);
        let engine = Styles::new(Root::new(t.path()), runner(kind, 0), Some(py));
        let style = engine.create_photo("Test", "a1b2c3d4e5f6").unwrap();
        let style = engine
            .compile(&style.id, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(style.status, "ready");
        assert_eq!(style.kind.as_deref(), Some("generative"));
    }
}

#[tokio::test]
async fn compile_failure_and_cleanup_failure_leave_error_status() {
    for cleanup in [false, true] {
        let t = fixture_root();
        let py = python(&t, true);
        let engine = Styles::new(Root::new(t.path()), runner("generative", 7), Some(py));
        let style = engine.create_photo("Test", "a1b2c3d4e5f6").unwrap();
        if cleanup {
            std::fs::create_dir(engine.root.style_dir(&style.id).unwrap().join("style.py"))
                .unwrap();
        }
        assert!(engine
            .compile(&style.id, CancellationToken::new())
            .await
            .is_err());
        let style = engine.root.load_style(&style.id).unwrap();
        assert_eq!(style.status, "error");
        assert!(style.extra["error"].is_string());
        assert!(!engine.log_lines(&style.id).is_empty());
    }
}
