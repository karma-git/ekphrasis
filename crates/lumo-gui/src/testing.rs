//! Fakes for GUI tests: an `App` on a fixture root with a fake Codex and fake models.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lumo::app::App;
use lumo_codex::runner::{CodexRun, CodexRunner, Log, Request, RunFuture};
use lumo_core::store::Root;
use lumo_core::testing::{fixture_root, TestRoot};
use tokio_util::sync::CancellationToken;

pub const PID: &str = "a1b2c3d4e5f6";
pub const OTHER: &str = "0f1e2d3c4b5a";
pub const SID: &str = "5c4b3a2f1e0d";
pub use lumo_core::testing::FIXTURE_PHOTOS;

pub struct FakeSegmenter;
impl lumo_masks::runtime::Segmenter for FakeSegmenter {
    fn infer(
        &self,
        key: &str,
        _inputs: &[lumo_masks::runtime::TensorData],
        _log: lumo_masks::runtime::Log<'_>,
    ) -> lumo_core::Result<lumo_masks::runtime::TensorData> {
        let (shape, values) = match key {
            "detector" => (vec![1, 8400, 6], vec![0.0; 8400 * 6]),
            "subject" => (
                vec![1, 1, 8, 8],
                (0..64)
                    .map(|i| if i % 8 > 1 && i % 8 < 6 { 1.0 } else { 0.0 })
                    .collect(),
            ),
            "lama" => (vec![1, 3, 512, 512], vec![0.8; 3 * 512 * 512]),
            _ => return Err(lumo_core::Error::BadInput("unknown fake model".into())),
        };
        Ok(lumo_masks::runtime::TensorData { shape, values })
    }
}

/// Copies the first input to the requested output. `delay` makes runs observable;
/// `fail` makes them fail; cancellation is honoured.
#[derive(Default)]
pub struct FakeCodex {
    pub last_request: Mutex<Option<Request>>,
    pub delay: Mutex<Duration>,
    pub fail: Mutex<bool>,
    pub runs: AtomicUsize,
    pub active: AtomicUsize,
    pub max_active: AtomicUsize,
}

impl CodexRunner for FakeCodex {
    fn run<'a>(
        &'a self,
        req: Request,
        cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a> {
        Box::pin(async move {
            *self.last_request.lock().unwrap() = Some(req.clone());
            self.runs.fetch_add(1, Ordering::SeqCst);
            let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(now, Ordering::SeqCst);
            if let Some(log) = &log {
                log("fake: работаю");
            }
            let delay = *self.delay.lock().unwrap();
            let cancelled = tokio::select! {
                _ = tokio::time::sleep(delay) => false,
                _ = cancel.cancelled() => true,
            };
            self.active.fetch_sub(1, Ordering::SeqCst);
            if cancelled {
                return Err(lumo_core::Error::Cancelled("Отменено".into()));
            }
            if *self.fail.lock().unwrap() {
                return Err(lumo_core::Error::Codex("fake failure".into()));
            }
            if req.sandbox != "read-only" {
                if let Some(out) = req
                    .prompt
                    .split("save it as `")
                    .nth(1)
                    .and_then(|s| s.split('`').next())
                {
                    image::open(&req.images[0])
                        .map_err(|e| lumo_core::Error::Image(e.to_string()))?
                        .save_with_format(req.workdir.join(out), image::ImageFormat::Png)
                        .map_err(|e| lumo_core::Error::Image(e.to_string()))?;
                }
            }
            Ok(CodexRun {
                recipe: None,
                thread_id: None,
                last_message: if req.prompt.starts_with("Write one Instagram caption") {
                    assert_eq!(req.sandbox, "read-only");
                    assert!(!req.images.is_empty());
                    "A short caption.".into()
                } else if req.sandbox == "read-only" {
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

pub fn fake_app() -> (TestRoot, App) {
    let (t, app, _) = fake_app_with_codex();
    (t, app)
}

pub fn fake_app_with_codex() -> (TestRoot, App, Arc<FakeCodex>) {
    let t = fixture_root();
    crate::bootstrap::prepare(t.path()).expect("prepare fixture root");
    let codex = Arc::new(FakeCodex::default());
    let app = App::with_dependencies(Root::new(t.path()), codex.clone(), Arc::new(FakeSegmenter))
        .unwrap();
    (t, app, codex)
}

pub fn ctx_for(app: App) -> crate::ctx::Ctx {
    let cache = tempfile::tempdir().unwrap().keep();
    crate::ctx::Ctx {
        app,
        cache: Arc::new(crate::cache::Cache::new(cache)),
        codex_ok: true,
    }
}

pub fn fake_ctx() -> (TestRoot, crate::ctx::Ctx) {
    let (t, app) = fake_app();
    (t, ctx_for(app))
}

pub fn fake_ctx_with_codex() -> (TestRoot, crate::ctx::Ctx, Arc<FakeCodex>) {
    let (t, app, codex) = fake_app_with_codex();
    (t, ctx_for(app), codex)
}

/// Two opaque red stickers of different sizes in a local pack.
pub fn test_pack() -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default();
    zip.start_file("manifest.json", opts).unwrap();
    zip.write_all(br#"{"version":1,"name":"Example","assets":[{"name":"Heart","file":"a.png","width":40},{"name":"Star","file":"b.png","width":15}]}"#).unwrap();
    for file in ["a.png", "b.png"] {
        zip.start_file(file, opts).unwrap();
        let mut data = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(24, 16, image::Rgba([255, 0, 0, 255]))
            .write_to(&mut data, image::ImageFormat::Png)
            .unwrap();
        zip.write_all(data.get_ref()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
