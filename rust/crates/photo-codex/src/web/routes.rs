use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Form, Multipart, Path, Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use pc_core::jobs::JobStatus;
use pc_core::store::current_version;
use pc_core::upload::{UploadReport, UploadReports};
use pc_core::{Error, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tower_http::services::ServeDir;

use super::templates::Templates;
use crate::app::App;

#[derive(Clone)]
pub struct WebState {
    pub app: App,
    pub templates: Arc<Templates>,
    pub reports: Arc<UploadReports>,
}

impl WebState {
    pub fn new(app: App) -> Self {
        Self {
            templates: Arc::new(Templates::new(&app.root)),
            app,
            reports: Arc::new(UploadReports::default()),
        }
    }
    pub(super) fn html(&self, name: &str, value: Value) -> WebResult<Response> {
        self.templates
            .render(name, &value)
            .map(|html| Html(html).into_response())
            .map_err(|e| WebError(Error::Codex(e.to_string())))
    }
}

pub struct WebError(pub Error);
pub(super) type WebResult<T> = std::result::Result<T, WebError>;
impl From<Error> for WebError {
    fn from(err: Error) -> Self {
        Self(err)
    }
}
impl From<std::io::Error> for WebError {
    fn from(err: std::io::Error) -> Self {
        Self(Error::Io(err))
    }
}
impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        let code = match &self.0 {
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::Busy => StatusCode::CONFLICT,
            Error::BadInput(_) | Error::History(_) => StatusCode::BAD_REQUEST,
            Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (code, self.0.to_string()).into_response()
    }
}

pub fn router(state: WebState) -> Router {
    let static_dir = state.app.root.static_dir();
    Router::new()
        .merge(super::tools::routes())
        .merge(super::masks::routes())
        .merge(super::styles::routes())
        .route("/", get(index))
        .route("/upload", post(upload))
        .route("/uploads/{id}", get(report))
        .route("/p/{pid}", get(photo))
        .route("/p/{pid}/edit", post(edit))
        .route("/p/{pid}/status", get(status))
        .route("/p/{pid}/current/{n}", post(set_current))
        .route("/p/{pid}/delete", post(delete))
        .route("/img/{pid}/{name}", get(image))
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .nest_service("/static", ServeDir::new(static_dir))
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024))
        .with_state(state)
}

pub async fn serve(app: App, host: &str, port: u16) -> Result<()> {
    if host != "127.0.0.1" {
        return Err(Error::BadInput("serve only supports 127.0.0.1".into()));
    }
    let stop = CancellationToken::new();
    let handle = serve_until(app, port, stop.clone()).await?;
    eprintln!("Photo Codex: http://{}", handle.addr);
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        stop.cancel();
    });
    handle.join.await.map_err(|e| Error::Codex(e.to_string()))?
}

/// A server started by [`serve_until`]: its address and the task that ends after `stop`.
pub struct ServerHandle {
    pub addr: SocketAddr,
    pub join: JoinHandle<Result<()>>,
}

/// Bind `127.0.0.1:port` now (a busy port is an error right away), then serve until `stop`.
pub async fn serve_until(app: App, port: u16, stop: CancellationToken) -> Result<ServerHandle> {
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    let addr = listener.local_addr()?;
    let router = router(WebState::new(app));
    let join = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move { stop.cancelled().await })
            .await?;
        Ok(())
    });
    Ok(ServerHandle { addr, join })
}

fn photos(state: &WebState) -> Result<Vec<Value>> {
    state
        .app
        .root
        .list_photos()?
        .iter()
        .map(|photo| {
            let mut value = json!(photo);
            value["thumb"] = json!(current_version(photo)?.file);
            value["busy"] = json!(state.app.jobs.photo_busy(&photo.id));
            Ok(value)
        })
        .collect()
}
fn ready_styles(state: &WebState) -> Result<Value> {
    Ok(json!(state
        .app
        .root
        .list_styles()?
        .into_iter()
        .filter(|s| s.status == "ready")
        .collect::<Vec<_>>()))
}

async fn index(State(state): State<WebState>) -> WebResult<Response> {
    state.html(
        "index.html",
        json!({"photos":photos(&state)?,"styles":ready_styles(&state)?}),
    )
}

async fn upload(State(state): State<WebState>, mut multipart: Multipart) -> WebResult<Response> {
    let mut results = Vec::new();
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| Error::BadInput(e.to_string()))?
    {
        if field.name() != Some("files") {
            continue;
        }
        let name = field.file_name().unwrap_or("").to_owned();
        if name.is_empty() {
            continue;
        }
        let bytes = field
            .bytes()
            .await
            .map_err(|e| Error::BadInput(e.to_string()))?;
        let app = state.app.clone();
        let item = tokio::task::spawn_blocking(move || {
            crate::service::import_files(&app, &[(name, bytes.to_vec())])
        })
        .await
        .map_err(|e| Error::Image(e.to_string()))??;
        results.extend(item);
    }
    if results.is_empty() {
        return Err(Error::BadInput("Не выбрано ни одного файла".into()).into());
    }
    let id = state.reports.save(UploadReport {
        results,
        batch_id: None,
    });
    Ok(Redirect::to(&format!("/uploads/{id}")).into_response())
}

async fn report(State(state): State<WebState>, Path(id): Path<String>) -> WebResult<Response> {
    let report = state.reports.get(&id);
    let missing = report.is_none();
    let mut response = state.html("upload_result.html", json!({"report":report}))?;
    if missing {
        *response.status_mut() = StatusCode::NOT_FOUND;
    }
    Ok(response)
}

#[derive(Deserialize)]
struct View {
    view: Option<u32>,
}
async fn photo(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    Query(query): Query<View>,
) -> WebResult<Response> {
    let meta = state.app.root.load_meta(&pid)?;
    let cur = current_version(&meta)?;
    let shown = meta
        .versions
        .iter()
        .find(|v| Some(v.n) == query.view)
        .unwrap_or(cur);
    let size = image::image_dimensions(state.app.root.photo_dir(&pid)?.join(&shown.file))
        .map_err(|e| Error::Image(e.to_string()))?;
    let job = state.app.jobs.get(&pid).map(|j| j.lock().unwrap().clone());
    state.html("photo.html",json!({"meta":meta,"cur":cur,"shown":shown,"original":meta.versions.first(),"shown_size":size,"job":job,"busy":state.app.jobs.photo_busy(&pid),"styles":ready_styles(&state)?}))
}

#[derive(Deserialize)]
struct Edit {
    prompt: String,
}
async fn edit(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    Form(form): Form<Edit>,
) -> WebResult<Response> {
    let job = state.app.start_edit(&pid, &form.prompt, None)?;
    let snapshot = job.lock().unwrap().clone();
    if snapshot.status == JobStatus::Error && snapshot.message == pc_core::error::BUSY_MESSAGE {
        return Err(Error::Busy.into());
    }
    state.html(
        "_status.html",
        json!({"meta":state.app.root.load_meta(&pid)?,"job":snapshot}),
    )
}

async fn status(State(state): State<WebState>, Path(pid): Path<String>) -> WebResult<Response> {
    let meta = state.app.root.load_meta(&pid)?;
    let job = state.app.jobs.get(&pid);
    let snapshot = job.as_ref().map(|j| j.lock().unwrap().clone());
    let mut response = state.html("_status.html", json!({"meta":meta,"job":snapshot}))?;
    if snapshot.is_some_and(|j| j.status == JobStatus::Done) {
        response
            .headers_mut()
            .insert("hx-refresh", HeaderValue::from_static("true"));
        if let Some(job) = job {
            state.app.jobs.remove_finished(&pid, &job);
        }
    }
    Ok(response)
}

async fn set_current(
    State(state): State<WebState>,
    Path((pid, n)): Path<(String, u32)>,
) -> WebResult<Response> {
    state.app.jobs.set_current(&pid, n)?;
    Ok(Redirect::to(&format!("/p/{pid}")).into_response())
}
async fn delete(State(state): State<WebState>, Path(pid): Path<String>) -> WebResult<Response> {
    state.app.jobs.delete(&pid)?;
    Ok(Redirect::to("/").into_response())
}

#[derive(Deserialize)]
struct Download {
    #[serde(default)]
    download: Option<String>,
}
async fn image(
    State(state): State<WebState>,
    Path((pid, name)): Path<(String, String)>,
    Query(query): Query<Download>,
) -> WebResult<Response> {
    let dir = std::fs::canonicalize(state.app.root.photo_dir(&pid)?)?;
    let path = std::fs::canonicalize(dir.join(&name))?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => return Err(Error::NotFound("image".into()).into()),
    };
    if path.parent() != Some(dir.as_path()) || !path.is_file() {
        return Err(Error::NotFound("image".into()).into());
    }
    let mut response = tokio::fs::read(&path).await?.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if query
        .download
        .as_deref()
        .is_some_and(|s| s == "1" || s == "true")
    {
        let meta = state.app.root.load_meta(&pid)?;
        let stem = std::path::Path::new(&meta.name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let filename = format!("{stem}-{name}");
        let value = format!(
            "attachment; filename*=UTF-8''{}",
            percent_encoding::utf8_percent_encode(&filename, percent_encoding::NON_ALPHANUMERIC)
        );
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&value).map_err(|e| Error::BadInput(e.to_string()))?,
        );
    }
    Ok(response)
}
