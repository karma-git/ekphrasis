use ek_codex::runner::{CodexRun, CodexRunner, Log, Request, RunFuture};
use ek_core::store::Root;
use ek_core::testing::fixture_root;
use ek_styles::batches::{Batch, BatchRef, Batches};
use ek_styles::service::Styles;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const SID: &str = "5c4b3a2f1e0d";
const PID: &str = "a1b2c3d4e5f6";
struct Fake {
    active: AtomicUsize,
    max: AtomicUsize,
    judge: AtomicUsize,
    fail: bool,
}
impl Fake {
    fn new(fail: bool) -> Arc<Self> {
        Arc::new(Self {
            active: AtomicUsize::new(0),
            max: AtomicUsize::new(0),
            judge: AtomicUsize::new(0),
            fail,
        })
    }
}
impl CodexRunner for Fake {
    fn run<'a>(
        &'a self,
        request: Request,
        _cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a> {
        Box::pin(async move {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max.fetch_max(active, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(60)).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            let message = if request.sandbox == "read-only" {
                let n = self.judge.fetch_add(1, Ordering::SeqCst);
                serde_json::json!({"score":if n.is_multiple_of(2){8}else{5},"reason":"fix colour"})
                    .to_string()
            } else {
                let out = request
                    .prompt
                    .split("save it as `")
                    .nth(1)
                    .unwrap()
                    .split('`')
                    .next()
                    .unwrap();
                if self.fail {
                    std::fs::write(request.workdir.join(out), b"partial")?;
                } else {
                    let (w, h) = image::image_dimensions(&request.images[0]).unwrap();
                    let color = if out.contains("_a1") {
                        [200, 20, 30]
                    } else {
                        [20, 200, 30]
                    };
                    image::RgbImage::from_pixel(w, h, image::Rgb(color))
                        .save(request.workdir.join(out))
                        .unwrap();
                }
                if let Some(log) = log {
                    log("generated");
                }
                "edited".into()
            };
            Ok(CodexRun {
                thread_id: None,
                last_message: message,
                returncode: Some(if self.fail { 7 } else { 0 }),
                started: std::time::SystemTime::now(),
                log: vec![],
            })
        })
    }
}
async fn done(batch: &BatchRef) -> Batch {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let value = batch.lock().unwrap().clone();
            if value.done {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("batch did not finish")
}
fn settings(root: &Root, qa: bool) {
    let mut style = root.load_style(SID).unwrap();
    style.extra.insert(
        "settings".into(),
        serde_json::json!({"harmonize":false,"qa":qa,"qa_threshold":9,"qa_attempts":2}),
    );
    root.save_style(&style).unwrap();
}

#[tokio::test]
async fn best_attempt_is_kept_and_python_fields_are_preserved() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, true);
    let engine = Styles::new(root.clone(), Fake::new(false));
    let store = Batches::new(engine);
    let batch = store.start(SID, &[PID.into()], true).unwrap();
    let batch = done(&batch).await;
    assert_eq!(batch.items[0].status, "done", "{}", batch.items[0].message);
    assert_eq!(batch.items[0].score, Some(8));
    assert_eq!(batch.items[0].attempts.len(), 2);
    let meta = root.load_meta(PID).unwrap();
    let v = meta.versions.last().unwrap();
    assert_eq!(v.parent, Some(0));
    assert_eq!(v.extra["style"], SID);
    assert_eq!(v.extra["mode"], "generative");
    assert_eq!(v.extra["attempts"][0]["score"], 8);
    assert_eq!(v.extra["attempts"][1]["score"], 5);
    assert_eq!(
        image::open(root.photo_dir(PID).unwrap().join(&v.file))
            .unwrap()
            .to_rgb8()
            .get_pixel(0, 0)
            .0,
        [200, 20, 30]
    );
    assert!(v.reply.contains("QA 8/10"));
}

#[tokio::test]
async fn codex_parallelism_is_two_and_duplicate_ids_are_removed() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, false);
    let fake = Fake::new(false);
    let engine = Styles::new(root.clone(), fake.clone());
    let store = Batches::new(engine);
    let ids = vec![
        PID.into(),
        "0f1e2d3c4b5a".into(),
        "9a8b7c6d5e4f".into(),
        PID.into(),
    ];
    let batch = store.start(SID, &ids, false).unwrap();
    let batch = done(&batch).await;
    assert_eq!(batch.items.len(), 3);
    assert!(
        batch.items.iter().all(|i| i.status == "done"),
        "{:?}",
        batch.items
    );
    assert_eq!(fake.max.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn failed_generation_leaves_no_partial_version_or_attempt_files() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, true);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(true)));
    let batch = store.start(SID, &[PID.into()], false).unwrap();
    assert_eq!(done(&batch).await.items[0].status, "error");
    assert_eq!(root.load_meta(PID).unwrap().current, 3);
    for name in ["v4.png", "v4_a1.png", "v4_a2.png"] {
        assert!(!root.photo_dir(PID).unwrap().join(name).exists());
    }
}

#[tokio::test]
async fn cancel_while_waiting_for_photo_leaves_metadata_alone() {
    let t = fixture_root();
    let root = Root::new(t.path());
    let engine = Styles::new(root.clone(), Fake::new(false));
    let guard = engine.photo_locks.try_lock(&root, PID).unwrap();
    let store = Batches::new(engine);
    let batch = store.start(SID, &[PID.into()], false).unwrap();
    let id = batch.lock().unwrap().id.clone();
    store.cancel(&id);
    assert_eq!(done(&batch).await.items[0].status, "error");
    assert_eq!(root.load_meta(PID).unwrap().current, 3);
    drop(guard);
}

#[tokio::test]
async fn script_and_lut_modes_apply_without_codex() {
    let t = fixture_root();
    let root = Root::new(t.path());
    let fake = Fake::new(true);
    let engine = Styles::new(root.clone(), fake.clone());
    let store = Batches::new(engine);
    let dir = root.style_dir(SID).unwrap();
    std::fs::write(
        dir.join("style.json"),
        serde_json::json!({"version": 2, "kind": "script",
            "ops": [{"op": "adjust", "exposure": 0.2}]})
        .to_string(),
    )
    .unwrap();
    ek_imaging::color::write_cube(
        &dir.join("style.cube"),
        &ek_imaging::color::Lut::identity(3).unwrap(),
        "identity",
    )
    .unwrap();
    for mode in ["lut", "script"] {
        let mut style = root.load_style(SID).unwrap();
        style.kind = Some(mode.into());
        root.save_style(&style).unwrap();
        let batch = store.start(SID, &["0f1e2d3c4b5a".into()], false).unwrap();
        let result = done(&batch).await;
        assert_eq!(
            result.items[0].status, "done",
            "{}",
            result.items[0].message
        );
    }
    assert_eq!(fake.max.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn recipe_script_applies_without_codex() {
    let t = fixture_root();
    let root = Root::new(t.path());
    let fake = Fake::new(true);
    let engine = Styles::new(root.clone(), fake.clone());
    let dir = root.style_dir(SID).unwrap();
    std::fs::write(
        dir.join("style.json"),
        serde_json::json!({"version": 2, "kind": "script",
            "ops": [{"op": "bw"}, {"op": "vignette", "amount": -0.4}]})
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        engine.set_kind(SID, "script").unwrap().kind.as_deref(),
        Some("script")
    );
    let store = Batches::new(engine);
    let batch = store.start(SID, &["0f1e2d3c4b5a".into()], false).unwrap();
    let result = done(&batch).await;
    let item = &result.items[0];
    assert_eq!(item.status, "done", "{}", item.message);
    let meta = root.load_meta("0f1e2d3c4b5a").unwrap();
    let version = ek_core::store::current_version(&meta).unwrap();
    assert_eq!(version.extra["recipe"]["version"], 3);
    assert_eq!(version.extra["recipe"]["ops"][0]["op"], "bw");
    let file = &version.file;
    let out = image::open(root.photo_dir("0f1e2d3c4b5a").unwrap().join(file))
        .unwrap()
        .to_rgb8();
    assert!(out.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));
    assert_eq!(fake.max.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn legacy_style_py_cannot_run() {
    let t = fixture_root();
    let root = Root::new(t.path());
    let engine = Styles::new(root.clone(), Fake::new(true));
    let dir = root.style_dir(SID).unwrap();
    std::fs::write(dir.join("style.py"), "# stub").unwrap();
    let err = engine.set_kind(SID, "script").unwrap_err();
    assert!(
        err.to_string().contains("style mode is unavailable"),
        "{err}"
    );
    let message = match engine.recipe(SID) {
        Err(e) => e.to_string(),
        Ok(_) => panic!("legacy style.py must not run"),
    };
    assert!(message.contains("перекомпилируйте"), "{message}");
}

#[tokio::test]
async fn batch_progress_bumps_change_counter_and_running_empties() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, false);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    let mut rx = store.subscribe();
    let ids = vec![PID.into(), "0f1e2d3c4b5a".into()];
    let batch = store.start(SID, &ids, false).unwrap();
    let id = batch.lock().unwrap().id.clone();
    assert_eq!(store.running(), vec![id]);
    let mut seen = 0;
    let watcher = async {
        while rx.changed().await.is_ok() {
            seen += 1;
            if batch.lock().unwrap().done {
                break;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), watcher)
        .await
        .expect("batch did not finish");
    // start, two items running, two log lines, two finishes — some may coalesce.
    assert!(seen >= 2, "seen {seen}");
    assert!(store.running().is_empty());
}
