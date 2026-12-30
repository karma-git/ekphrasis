use lumo_codex::runner::{CodexRun, CodexRunner, Log, Request, Role, RunFuture};
use lumo_core::store::Root;
use lumo_core::testing::fixture_root;
use lumo_styles::batches::{Batch, BatchRef, Batches};
use lumo_styles::service::Styles;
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
    custom: Option<Role>,
    requests: AtomicUsize,
    fail: bool,
}
impl Fake {
    fn new(fail: bool) -> Arc<Self> {
        Arc::new(Self {
            active: AtomicUsize::new(0),
            max: AtomicUsize::new(0),
            judge: AtomicUsize::new(0),
            custom: None,
            requests: AtomicUsize::new(0),
            fail,
        })
    }
    fn custom(role: Role, fail: bool) -> Arc<Self> {
        let mut fake = Self::new(fail);
        Arc::get_mut(&mut fake).unwrap().custom = Some(role);
        fake
    }
}
impl CodexRunner for Fake {
    fn is_codex(&self, role: Role) -> bool {
        self.custom != Some(role)
    }
    fn batch_route(&self, role: Role) -> lumo_core::Result<Option<String>> {
        Ok((!self.is_codex(role)).then(|| "mock-endpoint".into()))
    }
    fn run<'a>(
        &'a self,
        request: Request,
        _cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a> {
        Box::pin(async move {
            self.requests.fetch_add(1, Ordering::SeqCst);
            if self.fail && self.custom.is_some() {
                return Err(lumo_core::Error::Provider("Request timed out".into()));
            }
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
                recipe: None,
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
async fn api_failure_never_uses_qa_attempts_to_repeat_a_paid_request() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, true);
    let fake = Fake::custom(Role::Image, true);
    let store = Batches::new(Styles::new(root.clone(), fake.clone()));
    let batch = store.start(SID, &[PID.into()], false).unwrap();
    assert_eq!(done(&batch).await.items[0].status, "error");
    assert_eq!(fake.requests.load(Ordering::SeqCst), 1);
    assert_eq!(root.load_meta(PID).unwrap().current, 3);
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
    lumo_imaging::color::write_cube(
        &dir.join("style.cube"),
        &lumo_imaging::color::Lut::identity(3).unwrap(),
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
    let version = lumo_core::store::current_version(&meta).unwrap();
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

use lumo_styles::batches::{Action, State};

async fn settled(store: &Batches, id: &str) -> Batch {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let b = store.get(id).unwrap().lock().unwrap().clone();
            if b.status() != "running" {
                return b;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("batch did not settle")
}

fn series(root: &Root) -> Vec<String> {
    [
        (0, 40, 30),
        (0, 40, 30),
        (0, 40, 30),
        (130, 20, 50),
        (255, 40, 30),
    ]
    .into_iter()
    .map(|(value, w, h)| {
        let mut out = std::io::Cursor::new(Vec::new());
        image::GrayImage::from_pixel(w, h, image::Luma([value]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        root.import_upload(out.into_inner().as_slice(), Some("frame.png"))
            .unwrap()
            .unwrap()
    })
    .collect()
}

#[tokio::test]
async fn changed_generation_or_qa_provider_blocks_approval_after_restart() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, true);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    let batch = store
        .start_with_test(SID, &series(&root), false, true)
        .unwrap();
    let id = batch.lock().unwrap().id.clone();
    assert_eq!(settled(&store, &id).await.state, State::Review);
    drop(store);
    for role in [Role::Image, Role::Vision] {
        let fake = Fake::custom(role, false);
        let store = Batches::new(Styles::new(root.clone(), fake.clone()));
        let error = store.control(&id, Action::Approve).unwrap_err();
        assert!(error.to_string().contains("provider changed"));
        assert_eq!(fake.requests.load(Ordering::SeqCst), 0);
        assert_eq!(store.list()[0].state, State::Review);
    }
}

#[tokio::test]
async fn diverse_test_stops_for_review_then_approves_only_remaining_frames_across_restart() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, false);
    let ids = series(&root);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    let batch = store.start_with_test(SID, &ids, false, true).unwrap();
    let id = batch.lock().unwrap().id.clone();
    let reviewed = settled(&store, &id).await;
    assert_eq!(reviewed.state, State::Review);
    assert_eq!(reviewed.items.iter().filter(|i| i.sample).count(), 3);
    assert!(reviewed.items[3].sample && reviewed.items[4].sample);
    for item in &reviewed.items {
        assert_eq!(item.n, item.sample.then_some(1));
        assert_eq!(
            root.load_meta(&item.pid).unwrap().current,
            u32::from(item.sample)
        );
    }
    drop(store);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    assert_eq!(store.list()[0].state, State::Review);
    assert!(store.control(&id, Action::Resume).is_err());
    store.control(&id, Action::Approve).unwrap();
    assert!(store.control(&id, Action::Approve).is_err());
    let finished = settled(&store, &id).await;
    assert_eq!(finished.status(), "done");
    assert!(store.control(&id, Action::Rollback).is_err());
    for pid in ids {
        let photo = root.load_meta(&pid).unwrap();
        assert_eq!(photo.versions.len(), 2);
        assert_eq!(photo.versions[1].extra["batch_id"], id);
    }
}

#[tokio::test]
async fn rollback_restores_previous_selection_but_keeps_later_choices_and_test_history() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, false);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    let other = "0f1e2d3c4b5a";
    let batch = store
        .start_with_test(SID, &[PID.into(), other.into()], true, true)
        .unwrap();
    let id = batch.lock().unwrap().id.clone();
    let b = settled(&store, &id).await;
    settings(&root, true);
    assert!(
        store.control(&id, Action::Approve).is_err(),
        "style changed"
    );
    let mut meta = root.load_meta(other).unwrap();
    meta.current = 0;
    root.save_meta(&meta).unwrap();
    store.control(&id, Action::Rollback).unwrap();
    assert_eq!(root.load_meta(other).unwrap().current, 0);
    let restored = root.load_meta(PID).unwrap();
    assert_eq!(restored.current, 3);
    assert_eq!(restored.versions.last().unwrap().n, b.items[0].n.unwrap());
    assert_eq!(store.list()[0].state, State::RolledBack);
    assert!(store.control(&id, Action::Approve).is_err());
}

#[tokio::test]
async fn paused_work_resumes_under_an_exclusive_lease_and_cancel_stops_pending_items() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, false);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    let ids = series(&root);
    let batch = store.start(SID, &ids, true).unwrap();
    let id = batch.lock().unwrap().id.clone();
    store.control(&id, Action::Pause).unwrap();
    assert_eq!(settled(&store, &id).await.state, State::Paused);
    assert!(store.running().is_empty());
    let next = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    next.control(&id, Action::Resume).unwrap();
    assert_eq!(store.list()[0].state, State::Running);
    assert!(matches!(
        store.control(&id, Action::Resume),
        Err(lumo_core::Error::Busy)
    ));
    assert_eq!(settled(&next, &id).await.status(), "done");
    let batch = store.start(SID, &ids, true).unwrap();
    let id = batch.lock().unwrap().id.clone();
    store.control(&id, Action::Pause).unwrap();
    assert_eq!(settled(&store, &id).await.state, State::Paused);
    next.control(&id, Action::Cancel).unwrap();
    assert_eq!(store.list()[0].state, State::Cancelled);
    for pid in ids {
        assert_eq!(root.load_meta(&pid).unwrap().versions.len(), 2);
    }
}

#[tokio::test]
async fn interrupt_after_photo_commit_and_before_checkpoint_never_reapplies_the_edit() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, false);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    let batch = store.start(SID, &[PID.into()], false).unwrap();
    let mut interrupted = batch.lock().unwrap().clone();
    interrupted.items[0].status = "running".into();
    let actual = done(&batch).await;
    let path = root
        .base()
        .join("batches")
        .join(format!("{}.json", actual.id));
    lumo_core::meta::write_json(&path, &interrupted).unwrap();
    let next = Batches::new(Styles::new(root.clone(), Fake::new(true)));
    assert_eq!(next.list()[0].state, State::Paused);
    next.control(&actual.id, Action::Resume).unwrap();
    let recovered = settled(&next, &actual.id).await;
    assert_eq!(recovered.status(), "done");
    assert_eq!(recovered.items[0].n, actual.items[0].n);
    assert_eq!(root.load_meta(PID).unwrap().current, 4);
}

#[tokio::test]
async fn retry_only_failed_items_and_do_not_replace_interrupted_output() {
    let t = fixture_root();
    let root = Root::new(t.path());
    settings(&root, false);
    let ids = series(&root);
    let store = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    let batch = store.start(SID, &ids, false).unwrap();
    let id = batch.lock().unwrap().id.clone();
    let mut changed = root.load_meta(&ids[0]).unwrap();
    changed.current = 7;
    root.save_meta(&changed).unwrap();
    let result = settled(&store, &id).await;
    assert_eq!(result.status(), "error");
    assert!(!result.items[0].message.is_empty());
    changed.current = 0;
    root.save_meta(&changed).unwrap();
    let orphan = root.photo_dir(&ids[0]).unwrap().join("v1.png");
    std::fs::write(&orphan, b"partial").unwrap();
    let next = Batches::new(Styles::new(root.clone(), Fake::new(false)));
    next.control(&id, Action::Retry).unwrap();
    let result = settled(&next, &id).await;
    assert_eq!(result.status(), "done");
    assert_eq!(result.items[0].n, Some(2));
    assert_eq!(std::fs::read(orphan).unwrap(), b"partial");
    for pid in ids {
        assert_eq!(root.load_meta(&pid).unwrap().versions.len(), 2);
    }
}
