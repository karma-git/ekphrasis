use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pc_codex::runner::{CodexRun, CodexRunner, Log, Request as CodexRequest, RunFuture};
use pc_core::store::Root;
use pc_core::testing::{copy_dir, fixture_root, TestRoot};
use photo_codex::app::App;
use photo_codex::web::{router, WebState};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

const PID: &str = "a1b2c3d4e5f6";

struct FakeCodex;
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
impl CodexRunner for FakeCodex {
    fn run<'a>(
        &'a self,
        req: CodexRequest,
        _cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a> {
        Box::pin(async move {
            if req.prompt.contains("User request:") {
                assert!(req.prompt.contains("- сделай теплее\n- добавь зерно"));
            }
            if let Some(log) = log {
                log("fake edit");
            }
            if req.prompt.contains("photo pipeline engineer") {
                // Style compilation: answer with a generative spec.
                std::fs::write(
                    req.workdir.join("style.json"),
                    r#"{"kind":"generative","brief":"warm","summary":"ok"}"#,
                )
                .unwrap();
            } else if req.sandbox != "read-only" {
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
            Ok(CodexRun {
                thread_id: None,
                last_message: if req.sandbox == "read-only" {
                    r#"{"score":9,"reason":"ok"}"#.into()
                } else {
                    "Edited".into()
                },
                returncode: Some(0),
                started: SystemTime::now(),
                log: vec![],
            })
        })
    }
}

fn setup() -> (TestRoot, WebState) {
    let t = fixture_root();
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    for dir in ["templates", "static"] {
        copy_dir(&repo.join(dir), &t.path().join(dir)).unwrap();
    }
    let state = WebState::new(
        App::with_dependencies(
            Root::new(t.path()),
            Arc::new(FakeCodex),
            Arc::new(FakeSegmenter),
        )
        .unwrap(),
    );
    (t, state)
}

async fn call(
    state: &WebState,
    method: &str,
    url: &str,
    body: impl Into<Body>,
) -> axum::response::Response {
    router(state.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(url)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(body.into())
                .unwrap(),
        )
        .await
        .unwrap()
}
async fn text(response: axum::response::Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

#[tokio::test]
async fn gallery_photo_static_and_images() {
    let (_t, state) = setup();
    for url in ["/", &format!("/p/{PID}"), &format!("/p/{PID}?view=2")] {
        let response = call(&state, "GET", url, Body::empty()).await;
        assert_eq!(response.status(), StatusCode::OK, "{url}");
        assert!(text(response).await.contains("лес.jpg"));
    }
    let response = call(&state, "GET", "/static/style.css", Body::empty()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = call(
        &state,
        "GET",
        &format!("/img/{PID}/v1.png?download=1"),
        Body::empty(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "image/png");
    assert!(response.headers()["content-disposition"]
        .to_str()
        .unwrap()
        .contains("filename*=UTF-8''"));
    assert_eq!(
        call(&state, "GET", "/favicon.ico", Body::empty())
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    for url in [
        "/p/missing",
        &format!("/img/{PID}/meta.json"),
        &format!("/img/{PID}/..%2f..%2fpresets.yaml"),
        "/uploads/expired",
    ] {
        assert_eq!(
            call(&state, "GET", url, Body::empty()).await.status(),
            StatusCode::NOT_FOUND,
            "{url}"
        );
    }
}

#[tokio::test]
async fn busy_photo_refuses_mutations_then_switches_and_deletes() {
    let (_t, state) = setup();
    let guard = state
        .app
        .jobs
        .locks()
        .try_lock(&state.app.root, PID)
        .unwrap();
    for (url, body) in [
        (format!("/p/{PID}/edit"), "prompt=test"),
        (format!("/p/{PID}/current/1"), ""),
        (format!("/p/{PID}/delete"), ""),
    ] {
        assert_eq!(
            call(&state, "POST", &url, body).await.status(),
            StatusCode::CONFLICT
        );
    }
    assert!(
        text(call(&state, "GET", &format!("/p/{PID}"), Body::empty()).await)
            .await
            .contains("disabled")
    );
    drop(guard);
    assert_eq!(
        call(&state, "POST", &format!("/p/{PID}/current/99"), "")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&state, "POST", &format!("/p/{PID}/current/2"), "")
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(state.app.root.load_meta(PID).unwrap().current, 2);
    assert_eq!(
        call(&state, "POST", &format!("/p/{PID}/delete"), "")
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert!(state.app.root.load_meta(PID).is_err());
}

#[tokio::test]
async fn edit_background_job_refresh_and_error_codes() {
    let (_t, state) = setup();
    assert_eq!(
        call(&state, "POST", &format!("/p/{PID}/edit"), "prompt=+")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(&state, "POST", &format!("/p/{PID}/edit"), "prompt=test")
            .await
            .status(),
        StatusCode::OK
    );
    let job = state.app.jobs.get(PID).unwrap();
    let done =
        tokio::task::spawn_blocking(move || pc_core::jobs::wait(&job, Duration::from_secs(5)))
            .await
            .unwrap();
    assert_eq!(
        done.status,
        pc_core::jobs::JobStatus::Done,
        "{}",
        done.message
    );
    assert_eq!(
        state
            .app
            .root
            .load_meta(PID)
            .unwrap()
            .versions
            .last()
            .unwrap()
            .parent,
        Some(3)
    );
    let response = call(&state, "GET", &format!("/p/{PID}/status"), Body::empty()).await;
    assert_eq!(response.headers()["hx-refresh"], "true");
    assert!(state.app.jobs.get(PID).is_none());
    assert!(
        !call(&state, "GET", &format!("/p/{PID}/status"), Body::empty())
            .await
            .headers()
            .contains_key("hx-refresh")
    );
}

#[tokio::test]
async fn mixed_upload_has_report_without_losing_good_files() {
    let (t, state) = setup();
    let bytes = std::fs::read(t.path().join("data").join(PID).join("v1.png")).unwrap();
    let mut body = Vec::new();
    for (name, data) in [
        ("good.png", bytes.as_slice()),
        ("bad.png", b"bad".as_slice()),
    ] {
        body.extend_from_slice(format!("--test-boundary\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--test-boundary--\r\n");
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/upload")
                .header(
                    "content-type",
                    "multipart/form-data; boundary=test-boundary",
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let url = response.headers()["location"].to_str().unwrap();
    let report = text(call(&state, "GET", url, Body::empty()).await).await;
    assert!(report.contains("good.png"));
    assert!(report.contains("bad.png"));
    assert_eq!(state.app.root.list_photos().unwrap().len(), 4);
}

#[test]
fn public_bind_is_rejected() {
    let t = fixture_root();
    assert_cmd::Command::cargo_bin("photo-codex")
        .unwrap()
        .arg("--root")
        .arg(t.path())
        .args(["serve", "--host", "0.0.0.0"])
        .assert()
        .code(1);
}

#[tokio::test]
async fn tools_preview_sliders_crop_apply_and_export() {
    let (_t, state) = setup();
    for (key, _, _, _, _) in pc_imaging::ops::ADJ_RANGES {
        let value = if key == "exposure" { 0.5 } else { 25.0 };
        let adj = serde_json::json!({key:value}).to_string();
        let url = format!(
            "/p/{PID}/tools/preview?n=3&adj={}",
            percent_encoding::utf8_percent_encode(&adj, percent_encoding::NON_ALPHANUMERIC)
        );
        let response = call(&state, "GET", &url, Body::empty()).await;
        assert_eq!(response.status(), StatusCode::OK, "{key}");
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(image::load_from_memory(&bytes).is_ok());
    }
    let response = call(
        &state,
        "GET",
        &format!("/p/{PID}/tools/auto?n=3"),
        Body::empty(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = call(
        &state,
        "POST",
        &format!("/p/{PID}/tools/smartcrop"),
        "n=3&aspect=0.8&ops=%7B%7D",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let crop: serde_json::Value = serde_json::from_str(&text(response).await).unwrap();
    assert!(crop["w"].as_f64().unwrap() > 0.0);
    assert_eq!(state.app.root.load_meta(PID).unwrap().current, 3);
    let form = "n=2&ops=%7B%22rotate%22%3A90%2C%22max_side%22%3A16%7D";
    let guard = state
        .app
        .jobs
        .locks()
        .try_lock(&state.app.root, PID)
        .unwrap();
    assert_eq!(
        call(&state, "POST", &format!("/p/{PID}/tools/apply"), form)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    drop(guard);
    assert_eq!(
        call(&state, "POST", &format!("/p/{PID}/tools/apply"), form)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let meta = state.app.root.load_meta(PID).unwrap();
    assert_eq!(meta.current, 4);
    assert_eq!(meta.versions.last().unwrap().parent, Some(2));
    assert_eq!(meta.versions.last().unwrap().extra["mode"], "tools");
    for format in ["jpeg", "png", "webp"] {
        let response = call(
            &state,
            "GET",
            &format!("/p/{PID}/export/4?fmt={format}&q=78&max_side=10"),
            Body::empty(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().contains_key("content-disposition"));
        let im =
            image::load_from_memory(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        assert_eq!(im.width().max(im.height()), 10);
    }
    assert_eq!(
        call(
            &state,
            "GET",
            &format!("/p/{PID}/export/4?fmt=bad"),
            Body::empty()
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &state,
            "POST",
            &format!("/p/{PID}/tools/smartcrop"),
            "n=3&aspect=0&ops=%7B%7D"
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &state,
            "GET",
            &format!("/p/{PID}/tools/preview?n=99"),
            Body::empty()
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn smartcrop_accepts_browser_formdata() {
    let (_t, state) = setup();
    let body="--browser\r\nContent-Disposition: form-data; name=\"n\"\r\n\r\n3\r\n--browser\r\nContent-Disposition: form-data; name=\"aspect\"\r\n\r\n0.8\r\n--browser\r\nContent-Disposition: form-data; name=\"ops\"\r\n\r\n{}\r\n--browser--\r\n";
    let response = router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/p/{PID}/tools/smartcrop"))
                .header("content-type", "multipart/form-data; boundary=browser")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let crop: serde_json::Value = serde_json::from_str(&text(response).await).unwrap();
    assert!(crop["w"].as_f64().unwrap() > 0.0);
}

#[tokio::test]
async fn export_form_accepts_empty_max_side() {
    let (_t, state) = setup();
    let response = call(
        &state,
        "GET",
        &format!("/p/{PID}/export/3?fmt=png&q=92&max_side="),
        Body::empty(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let im = image::load_from_memory(&bytes).unwrap();
    assert_eq!((im.width(), im.height()), (64, 48));
}

#[tokio::test]
async fn mask_routes_warm_find_people_and_remove_background() {
    let (_t, state) = setup();
    assert_eq!(
        call(&state, "POST", "/mask/warm", "").await.status(),
        StatusCode::OK
    );
    let response = call(&state, "POST", &format!("/p/{PID}/mask/people"), "n=3").await;
    assert_eq!(response.status(), StatusCode::OK);
    let value: serde_json::Value = serde_json::from_str(&text(response).await).unwrap();
    assert!(value["labels"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    assert_eq!(value["people"].as_array().unwrap().len(), 0);
    assert_eq!(
        call(
            &state,
            "POST",
            &format!("/p/{PID}/mask/background"),
            "n=2&mode=bad"
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &state,
            "POST",
            &format!("/p/{PID}/mask/background"),
            "n=2&mode=transparent"
        )
        .await
        .status(),
        StatusCode::OK
    );
    let job = state.app.jobs.get(PID).unwrap();
    let done =
        tokio::task::spawn_blocking(move || pc_core::jobs::wait(&job, Duration::from_secs(15)))
            .await
            .unwrap();
    assert_eq!(
        done.status,
        pc_core::jobs::JobStatus::Done,
        "{}",
        done.message
    );
    let meta = state.app.root.load_meta(PID).unwrap();
    assert_eq!(meta.versions.last().unwrap().parent, Some(2));
    assert_eq!(
        meta.versions.last().unwrap().extra["mode"],
        "bg-transparent"
    );
}

#[tokio::test]
async fn mask_erase_accepts_uploaded_png_and_creates_branch() {
    let (_t, state) = setup();
    let mask = image::GrayImage::from_fn(64, 48, |x, y| {
        image::Luma([if (20..40).contains(&x) && (10..30).contains(&y) {
            255
        } else {
            0
        }])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageLuma8(mask)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut body=b"--erase\r\nContent-Disposition: form-data; name=\"n\"\r\n\r\n2\r\n--erase\r\nContent-Disposition: form-data; name=\"mask\"; filename=\"mask.png\"\r\nContent-Type: image/png\r\n\r\n".to_vec();
    body.extend_from_slice(png.get_ref());
    body.extend_from_slice(b"\r\n--erase--\r\n");
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/p/{PID}/mask/erase"))
                .header("content-type", "multipart/form-data; boundary=erase")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let job = state.app.jobs.get(PID).unwrap();
    let done =
        tokio::task::spawn_blocking(move || pc_core::jobs::wait(&job, Duration::from_secs(15)))
            .await
            .unwrap();
    assert_eq!(
        done.status,
        pc_core::jobs::JobStatus::Done,
        "{}",
        done.message
    );
    let meta = state.app.root.load_meta(PID).unwrap();
    assert_eq!(meta.versions.last().unwrap().parent, Some(2));
    assert_eq!(meta.versions.last().unwrap().extra["mode"], "erase-lama");
}

#[tokio::test]
async fn style_pages_creation_settings_and_three_photo_batch() {
    let (_t, state) = setup();
    assert_eq!(
        call(&state, "GET", "/styles", Body::empty()).await.status(),
        StatusCode::OK
    );
    let response = call(
        &state,
        "POST",
        &format!("/styles/from-photo/{PID}"),
        "name=Warm",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let location = response.headers()["location"].to_str().unwrap().to_owned();
    let sid = location.rsplit('/').next().unwrap();
    for _ in 0..100 {
        if state.app.root.load_style(sid).unwrap().status == "ready" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(state.app.root.load_style(sid).unwrap().status, "ready");
    assert_eq!(
        call(&state, "GET", &location, Body::empty()).await.status(),
        StatusCode::OK
    );
    let response = call(&state, "GET", &format!("{location}/status"), Body::empty()).await;
    assert_eq!(response.headers()["hx-refresh"], "true");
    assert_eq!(
        call(
            &state,
            "POST",
            &format!("{location}/settings"),
            "qa=1&qa_threshold=7&qa_attempts=2&harmonize_strength=0.6"
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        call(
            &state,
            "POST",
            &format!("{location}/kind"),
            "kind=generative"
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        call(&state, "POST", &format!("{location}/kind"), "kind=missing")
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let form=format!("style_id={sid}&photo_ids={PID}&photo_ids=0f1e2d3c4b5a&photo_ids=9a8b7c6d5e4f&from_original=1");
    let response = call(&state, "POST", "/apply", form).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let location = response.headers()["location"].to_str().unwrap().to_owned();
    let bid = location.rsplit('/').next().unwrap();
    for _ in 0..200 {
        if state.app.batches.get(bid).unwrap().lock().unwrap().done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let batch = state.app.batches.get(bid).unwrap().lock().unwrap().clone();
    assert!(batch.done);
    assert_eq!(batch.items.len(), 3);
    assert!(
        batch.items.iter().all(|i| i.status == "done"),
        "{:?}",
        batch.items
    );
    assert_eq!(
        call(&state, "GET", &location, Body::empty()).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        call(&state, "GET", &format!("{location}/items"), Body::empty())
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(&state, "GET", "/batches/missing", Body::empty())
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

async fn http_get(addr: std::net::SocketAddr, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn serve_until_binds_now_stops_on_token_and_jobs_survive() {
    let (t, state) = setup();
    let app = state.app.clone();
    let stop = CancellationToken::new();
    let handle = photo_codex::web::serve_until(app.clone(), 0, stop.clone())
        .await
        .unwrap();
    assert_ne!(handle.addr.port(), 0);
    assert!(handle.addr.ip().is_loopback());
    let page = http_get(handle.addr, "/").await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");

    let busy =
        photo_codex::web::serve_until(app.clone(), handle.addr.port(), CancellationToken::new())
            .await;
    assert!(
        busy.is_err(),
        "second bind on a busy port must fail at once"
    );

    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let dir = t.path().join("data").join(PID);
    let job = app
        .jobs
        .start(
            PID,
            "долго",
            "t",
            None,
            Box::new(move |_, _, _, out| {
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                std::fs::write(dir.join(out), b"x")?;
                Ok(("ok".into(), Default::default()))
            }),
        )
        .unwrap();
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(3), handle.join)
        .await
        .expect("server did not stop in 3 s")
        .unwrap()
        .unwrap();
    release_tx.send(()).unwrap();
    let done =
        tokio::task::spawn_blocking(move || pc_core::jobs::wait(&job, Duration::from_secs(5)))
            .await
            .unwrap();
    assert_eq!(
        done.status,
        pc_core::jobs::JobStatus::Done,
        "{:?}",
        done.log
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn style_can_be_duplicated_and_the_copy_edited() {
    let (_t, state) = setup();
    let response = call(&state, "POST", "/styles/new", "name=Warm&prompt=warm").await;
    let sid = response.headers()["location"]
        .to_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_owned();
    let ready = |id: String| {
        let state = state.clone();
        async move {
            for _ in 0..200 {
                if state.app.root.load_style(&id).unwrap().status != "compiling" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    };
    ready(sid.clone()).await;
    let response = call(&state, "POST", &format!("/styles/{sid}/duplicate"), "").await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let copy = response.headers()["location"]
        .to_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_owned();
    assert_ne!(copy, sid);
    let page = call(&state, "GET", &format!("/styles/{copy}"), Body::empty()).await;
    let html = String::from_utf8(
        to_bytes(page.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Warm (копия)"));
    assert!(html.contains(&format!("/styles/{copy}/edit")));
    assert!(html.contains(&format!("href=\"/styles/{sid}\"")));
    let response = call(
        &state,
        "POST",
        &format!("/styles/{copy}/edit"),
        "name=Cold&prompt=cold%0Agrain",
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    ready(copy.clone()).await;
    let edited = state.app.root.load_style(&copy).unwrap();
    assert_eq!(edited.name, "Cold");
    assert_eq!(edited.steps, ["cold", "grain"]);
    assert_ne!(edited.status, "compiling");
    assert_eq!(state.app.root.load_style(&sid).unwrap().steps, ["warm"]);
}
