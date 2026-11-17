//! `service` gives the same bytes as the web routes and the CLI (requirement R7.9, R8.4).

use assert_cmd::Command;
use axum::body::{to_bytes, Body};
use axum::http::Request;
use pc_core::store::{current_version, Root};
use pc_core::testing::{copy_dir, fixture_root, TestRoot};
use pc_imaging::ops::{parse_ops_str, Adj};
use photo_codex::app::App;
use photo_codex::service;
use photo_codex::web::{router, WebState};
use tower::ServiceExt;

const PID: &str = "a1b2c3d4e5f6";
const OPS: &str = r#"{"rotate":90,"flipH":true,"crop":{"x":2,"y":1,"w":6,"h":5},"adj":{"contrast":20,"temp":-15}}"#;

fn app(t: &TestRoot) -> App {
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for dir in ["templates", "static"] {
        copy_dir(&repo.join(dir), &t.path().join(dir)).unwrap();
    }
    App::new(Root::new(t.path())).unwrap()
}

fn current_bytes(root: &Root) -> Vec<u8> {
    let meta = root.load_meta(PID).unwrap();
    std::fs::read(
        root.photo_dir(PID)
            .unwrap()
            .join(&current_version(&meta).unwrap().file),
    )
    .unwrap()
}

async fn web(app: &App, method: &str, url: &str, body: String) -> Vec<u8> {
    let response = router(WebState::new(app.clone()))
        .oneshot(
            Request::builder()
                .method(method)
                .uri(url)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(
        response.status().is_success() || response.status().is_redirection(),
        "{}",
        response.status()
    );
    to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec()
}

#[tokio::test]
async fn apply_tools_matches_web_and_cli() {
    let (a, b, c) = (fixture_root(), fixture_root(), fixture_root());
    let ops = parse_ops_str(OPS).unwrap();

    let svc = app(&a);
    let meta = service::apply_tools(&svc, PID, 2, &ops).unwrap();
    assert!(current_version(&meta)
        .unwrap()
        .prompt
        .as_deref()
        .unwrap()
        .starts_with("Ручная правка"));

    let webapp = app(&b);
    let form = format!(
        "n=2&ops={}",
        percent_encoding::utf8_percent_encode(OPS, percent_encoding::NON_ALPHANUMERIC)
    );
    web(&webapp, "POST", &format!("/p/{PID}/tools/apply"), form).await;

    let out = Command::cargo_bin("photo-codex")
        .unwrap()
        .env_remove("PHOTO_CODEX_ROOT")
        .arg("--root")
        .arg(c.path())
        .args(["tools", "apply", PID, "--from", "2", "--ops", OPS])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let expected = current_bytes(&svc.root);
    assert_eq!(current_bytes(&webapp.root), expected);
    assert_eq!(current_bytes(&Root::new(c.path())), expected);
}

#[tokio::test]
async fn export_matches_web_and_keeps_meta() {
    let t = fixture_root();
    let app = app(&t);
    let before = std::fs::read(app.root.photo_dir(PID).unwrap().join("meta.json")).unwrap();
    for (name, format) in ["jpeg", "webp", "png"]
        .iter()
        .map(|n| (*n, service::parse_format(n).unwrap()))
    {
        let out = service::export(&app, PID, 3, format, 78, Some(10)).unwrap();
        assert!(out.filename.ends_with(format.extension()));
        let body = web(
            &app,
            "GET",
            &format!("/p/{PID}/export/3?fmt={name}&q=78&max_side=10"),
            String::new(),
        )
        .await;
        assert_eq!(out.bytes, body, "{name}");
    }
    assert!(service::parse_format("gif").is_err());
    let after = std::fs::read(app.root.photo_dir(PID).unwrap().join("meta.json")).unwrap();
    assert_eq!(before, after);
}

#[test]
fn preview_is_at_most_1600_px_and_bad_aspect_is_refused() {
    let t = fixture_root();
    let app = app(&t);
    let im = service::preview_rgba(&app, PID, 3, &Adj::from_pairs(&[("exposure", 0.5)])).unwrap();
    assert!(im.width().max(im.height()) <= 1600);
    assert!(service::smart_crop(&app, PID, 3, &Default::default(), 0.0).is_err());
    assert!(service::smart_crop(&app, PID, 3, &Default::default(), 0.8).is_ok());
    service::auto_adj(&app, PID, 3).unwrap();
}

struct FakeSegmenter;
impl pc_masks::runtime::Segmenter for FakeSegmenter {
    fn infer(
        &self,
        key: &str,
        _inputs: &[pc_masks::runtime::TensorData],
        _log: pc_masks::runtime::Log<'_>,
    ) -> pc_core::Result<pc_masks::runtime::TensorData> {
        let (shape, values) = match key {
            "detector" => (vec![1, 8400, 6], vec![0.0; 8400 * 6]),
            "subject" => (
                vec![1, 1, 8, 8],
                (0..64)
                    .map(|i| if i % 8 > 1 && i % 8 < 6 { 1.0 } else { 0.0 })
                    .collect(),
            ),
            "lama" => (vec![1, 3, 512, 512], vec![0.8; 3 * 512 * 512]),
            _ => return Err(pc_core::Error::BadInput("unknown fake model".into())),
        };
        Ok(pc_masks::runtime::TensorData { shape, values })
    }
}

/// Copies the first input image to the requested output.
struct FakeCodex;
impl pc_codex::runner::CodexRunner for FakeCodex {
    fn run<'a>(
        &'a self,
        req: pc_codex::runner::Request,
        _cancel: tokio_util::sync::CancellationToken,
        _log: Option<pc_codex::runner::Log>,
    ) -> pc_codex::runner::RunFuture<'a> {
        Box::pin(async move {
            if req.sandbox != "read-only" {
                let out = req
                    .prompt
                    .split("save it as `")
                    .nth(1)
                    .unwrap()
                    .split('`')
                    .next()
                    .unwrap();
                image::open(&req.images[0])
                    .unwrap()
                    .save_with_format(req.workdir.join(out), image::ImageFormat::Png)
                    .unwrap();
            }
            Ok(pc_codex::runner::CodexRun {
                thread_id: None,
                last_message: if req.sandbox == "read-only" {
                    r#"{"score":9,"reason":"ok"}"#.into()
                } else {
                    "Edited".into()
                },
                returncode: Some(0),
                started: std::time::SystemTime::now(),
                log: vec![],
            })
        })
    }
}

fn fake_app(t: &TestRoot) -> App {
    App::with_dependencies(
        Root::new(t.path()),
        std::sync::Arc::new(FakeCodex),
        std::sync::Arc::new(FakeSegmenter),
    )
    .unwrap()
}

fn png_bytes() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(12, 9, image::Rgb([10, 120, 200]))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[test]
fn import_paths_reports_each_file_and_skips_broken_ones() {
    let t = fixture_root();
    let app = fake_app(&t);
    let src = tempfile::tempdir().unwrap();
    let good = src.path().join("good.png");
    let bad = src.path().join("bad.jpg");
    std::fs::write(&good, png_bytes()).unwrap();
    std::fs::write(&bad, b"not an image").unwrap();
    let before = app.root.list_photos().unwrap().len();
    let results = service::import_paths(&app, &[good, bad]).unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].name, "good.png");
    assert!(results[0].photo_id.is_some());
    assert!(results[1].photo_id.is_none());
    assert_eq!(app.root.list_photos().unwrap().len(), before + 1);
    let dirs = std::fs::read_dir(app.root.data()).unwrap().count();
    assert_eq!(dirs, before + 1, "a broken file must not leave a directory");
}

#[test]
fn erase_and_background_create_versions() {
    let t = fixture_root();
    let app = fake_app(&t);
    let size = service::source_size(&app, PID, 3).unwrap();
    let mut mask = image::GrayImage::new(size.0, size.1);
    mask.put_pixel(1, 1, image::Luma([255]));
    let job = service::start_erase(
        &app,
        PID,
        pc_masks::operations::EraseSpec {
            base: Some(3),
            engine: "lama".into(),
            hint: String::new(),
            people: 0,
            mask,
            keep: None,
        },
    )
    .unwrap();
    let done = pc_core::jobs::wait(&job, std::time::Duration::from_secs(10));
    assert_eq!(
        done.status,
        pc_core::jobs::JobStatus::Done,
        "{:?}",
        done.log
    );
    for mode in ["transparent", "color", "blur"] {
        let job = service::start_background(
            &app,
            PID,
            pc_masks::operations::BackgroundSpec {
                base: None,
                mode: mode.into(),
                color: "#ff0000".into(),
                blur: 20,
            },
        )
        .unwrap();
        let done = pc_core::jobs::wait(&job, std::time::Duration::from_secs(10));
        assert_eq!(
            done.status,
            pc_core::jobs::JobStatus::Done,
            "{mode}: {:?}",
            done.log
        );
    }
    assert_eq!(app.root.load_meta(PID).unwrap().versions.len(), 8);
    let found = service::people(&app, PID, 3).unwrap();
    assert!(found.people.is_empty());
    assert_eq!(found.labels.dimensions(), found.size);
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_style_imports_new_files_and_starts_one_batch() {
    let t = fixture_root();
    let app = fake_app(&t);
    let sid = "5c4b3a2f1e0d";
    let applied = service::apply_style(
        &app,
        sid,
        &[PID.into()],
        &[("new.png".into(), png_bytes())],
        false,
    )
    .unwrap();
    assert_eq!(applied.results.len(), 1);
    let bid = applied.batch_id.unwrap();
    let batch = app.batches.get(&bid).unwrap();
    assert_eq!(batch.lock().unwrap().items.len(), 2);
    for _ in 0..500 {
        if batch.lock().unwrap().done {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let batch = batch.lock().unwrap().clone();
    assert!(
        batch.items.iter().all(|i| i.status == "done"),
        "{:?}",
        batch.items
    );
    assert!(service::apply_style(&app, sid, &[], &[], false).is_err());
}
