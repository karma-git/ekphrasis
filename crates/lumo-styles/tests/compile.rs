#![cfg(unix)]
use lumo_codex::runner::{CodexRun, CodexRunner, Log, Request, RunFuture};
use lumo_core::store::Root;
use lumo_core::testing::fixture_root;
use lumo_styles::service::{Settings, Styles};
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
            let spec = match self.kind {
                "bad-json" => "broken".to_owned(),
                "script" => serde_json::json!({"version":2,"kind":"script","brief":"look",
                    "summary":"ready","ops":[{"op":"adjust","temperature":30,"contrast":10}]})
                .to_string(),
                "spatial" => serde_json::json!({"version":2,"kind":"script","brief":"look",
                    "summary":"ready","ops":[{"op":"adjust","saturation":-20},
                    {"op":"grain","amount":0.05}]})
                .to_string(),
                "masked" => serde_json::json!({"version":3,"kind":"script","ops":[
                    {"op":"bw","mask":"subject"}
                ]})
                .to_string(),
                // A recipe Rust must reject.
                "bad-ops" => serde_json::json!({"kind":"script","brief":"look","summary":"ready",
                    "ops":[{"op":"posterize","levels":4}]})
                .to_string(),
                // Legacy-style output: kind script but no recipe.
                "no-ops" => serde_json::json!({"kind":"script","brief":"look","summary":"ready"})
                    .to_string(),
                kind => {
                    serde_json::json!({"kind":kind,"brief":"look","summary":"ready"}).to_string()
                }
            };
            std::fs::write(request.workdir.join("style.json"), spec)?;
            Ok(CodexRun {
                recipe: None,
                thread_id: None,
                last_message: "compiled".into(),
                returncode: Some(self.exit),
                started: std::time::SystemTime::now(),
                log: vec![],
            })
        })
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
    let engine = Styles::new(Root::new(t.path()), runner("generative", 0));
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
async fn recipe_compiles_and_bakes_lut_without_python() {
    let t = fixture_root();
    let fake = runner("script", 0);
    let engine = Styles::new(Root::new(t.path()), fake.clone());
    let style = engine.create_photo("Warm", "0f1e2d3c4b5a").unwrap();
    let style = engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
    assert_eq!(style.status, "ready");
    assert_eq!(style.kind.as_deref(), Some("script"));
    assert_eq!(style.brief, "look");
    assert_eq!(style.extra["lut"]["ok"], true);
    assert_eq!(style.extra["lut"]["size"], 17);
    assert!(style.extra["lut"].get("partial").is_none());
    // A colour-only recipe is reproduced by its LUT almost exactly.
    assert!(style.extra["lut"]["mae"].as_f64().unwrap() < 1.0);
    let dir = engine.root.style_dir(&style.id).unwrap();
    assert!(dir.join("style_test.png").is_file());
    assert!(dir.join("style.cube").is_file());
    assert!(!dir.join("style.py").exists());
    assert!(engine
        .log_lines(&style.id)
        .iter()
        .any(|l| l.contains("эталон")));
    assert_eq!(
        engine.set_kind(&style.id, "lut").unwrap().kind.as_deref(),
        Some("lut")
    );
    assert_eq!(
        engine
            .set_kind(&style.id, "script")
            .unwrap()
            .kind
            .as_deref(),
        Some("script")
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
async fn spatial_ops_mark_lut_as_partial() {
    let t = fixture_root();
    let engine = Styles::new(Root::new(t.path()), runner("spatial", 0));
    let style = engine.create_text("Film", "film look").unwrap();
    let style = engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(style.kind.as_deref(), Some("script"));
    assert_eq!(style.extra["lut"]["partial"], true);
}

#[tokio::test]
async fn invalid_recipe_and_json_fall_back_to_generative() {
    for kind in ["bad-ops", "no-ops", "bad-json", "generative"] {
        let t = fixture_root();
        let engine = Styles::new(Root::new(t.path()), runner(kind, 0));
        let style = engine.create_photo("Test", "a1b2c3d4e5f6").unwrap();
        let style = engine
            .compile(&style.id, CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(style.status, "ready", "{kind}");
        assert_eq!(style.kind.as_deref(), Some("generative"), "{kind}");
        assert!(engine.set_kind(&style.id, "script").is_err(), "{kind}");
    }
}

#[tokio::test]
async fn legacy_style_py_asks_to_recompile() {
    let t = fixture_root();
    let engine = Styles::new(Root::new(t.path()), runner("generative", 0));
    let style = engine.create_photo("Old", "0f1e2d3c4b5a").unwrap();
    let dir = engine.root.style_dir(&style.id).unwrap();
    std::fs::write(dir.join("style.py"), "# legacy").unwrap();
    std::fs::write(
        dir.join("style.json"),
        serde_json::json!({"kind":"script","brief":"b","summary":"s"}).to_string(),
    )
    .unwrap();
    let mut meta = engine.root.load_style(&style.id).unwrap();
    meta.status = "ready".into();
    engine.root.save_style(&meta).unwrap();
    let message = engine.recipe(&style.id).unwrap_err().to_string();
    assert!(message.contains("перекомпилируйте"), "{message}");
    assert!(engine.set_kind(&style.id, "script").is_err());
    assert!(engine.bake_lut(&meta).is_err());
    // Recompiling replaces the legacy script with a recipe.
    let engine = Styles::new(Root::new(t.path()), runner("script", 0));
    let style = engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(style.kind.as_deref(), Some("script"));
    assert!(!dir.join("style.py").exists());
    assert!(engine.recipe(&style.id).is_ok());
}

#[tokio::test]
async fn compile_failure_and_cleanup_failure_leave_error_status() {
    for cleanup in [false, true] {
        let t = fixture_root();
        let engine = Styles::new(Root::new(t.path()), runner("generative", 7));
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

#[tokio::test]
async fn compile_bumps_change_counter() {
    let t = fixture_root();
    let engine = Styles::new(Root::new(t.path()), runner("generative", 0));
    let rx = engine.subscribe();
    let style = engine.create_photo("Warm", "a1b2c3d4e5f6").unwrap();
    let created = *rx.borrow();
    assert!(created > 0, "create");
    engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap();
    assert!(*rx.borrow() > created, "compile");
}

#[tokio::test]
async fn duplicate_copies_a_ready_style_and_edits_stay_on_the_copy() {
    let t = fixture_root();
    let engine = Styles::new(Root::new(t.path()), runner("script", 0));
    let style = engine.create_photo("Warm", "0f1e2d3c4b5a").unwrap();
    let style = engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap();
    engine.set_kind(&style.id, "lut").unwrap();
    let copy = engine.duplicate(&style.id, "").unwrap();
    assert_ne!(copy.id, style.id);
    assert_eq!(copy.name, "Warm (копия)");
    assert_eq!(copy.status, "ready");
    assert_eq!(copy.kind.as_deref(), Some("lut"));
    assert_eq!(copy.extra["forked_from"]["id"], style.id.as_str());
    let dir = engine.root.style_dir(&copy.id).unwrap();
    for file in ["style.json", "style.cube", "ref_after.png"] {
        assert!(dir.join(file).is_file(), "{file}");
    }
    assert_eq!(engine.root.load_style(&copy.id).unwrap(), copy);

    let (_, changed) = engine
        .edit(&copy.id, " Cold ", &copy.steps.join("\n"))
        .unwrap();
    assert!(!changed);
    let (edited, changed) = engine.edit(&copy.id, "", "сделай холоднее\n\n").unwrap();
    assert!(changed);
    assert_eq!(edited.name, "Cold");
    assert_eq!(edited.steps, ["сделай холоднее"]);
    assert_eq!(edited.extra["steps_edited"], true);
    assert!(engine.edit(&copy.id, "x", " \n").is_err());
    let original = engine.root.load_style(&style.id).unwrap();
    assert_eq!(original.name, "Warm");
    assert_eq!(original.steps, style.steps);

    let named = engine.duplicate(&style.id, " Mine ").unwrap();
    assert_eq!(named.name, "Mine");
    let mut busy = engine.root.load_style(&named.id).unwrap();
    busy.status = "compiling".into();
    engine.root.save_style(&busy).unwrap();
    assert!(matches!(
        engine.duplicate(&named.id, ""),
        Err(lumo_core::Error::Busy)
    ));
    assert!(matches!(
        engine.edit(&named.id, "", "x"),
        Err(lumo_core::Error::Busy)
    ));
}

#[tokio::test]
async fn a_mask_failure_does_not_change_a_local_recipe_to_generative() {
    let t = fixture_root();
    let engine = Styles::new(Root::new(t.path()), runner("masked", 0));
    let style = engine.create_photo("Mask", "0f1e2d3c4b5a").unwrap();
    let failure = engine
        .compile(&style.id, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(failure.to_string().contains("segmentation provider"));
    let saved = engine.root.load_style(&style.id).unwrap();
    assert_eq!(saved.status, "error");
    assert_ne!(saved.kind.as_deref(), Some("generative"));
}
