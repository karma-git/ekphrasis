use super::form::TextForm;
use super::routes::{WebResult, WebState};
use axum::extract::{Form, FromRequest, Multipart, Path, Request, State};
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use pc_core::upload::UploadReport;
use pc_core::{Error, Result};
use pc_styles::service::Settings;
use serde::Deserialize;
use serde_json::json;
use tokio_util::sync::CancellationToken;

pub fn routes() -> Router<WebState> {
    Router::new()
        .route("/styles", get(index))
        .route("/styles/new", post(new))
        .route("/styles/from-photo/{pid}", post(from_photo))
        .route("/styles/{sid}", get(show))
        .route("/styles/{sid}/status", get(status))
        .route("/styles/{sid}/recompile", post(recompile))
        .route("/styles/{sid}/kind", post(kind))
        .route("/styles/{sid}/settings", post(settings))
        .route("/styles/{sid}/bake-lut", post(bake))
        .route("/styles/{sid}/lut", get(lut))
        .route("/styles/{sid}/delete", post(delete))
        .route("/styles/{sid}/img/{name}", get(image))
        .route("/apply", post(apply))
        .route("/batches/{bid}", get(batch))
        .route("/batches/{bid}/items", get(batch_items))
}
fn redirect(sid: &str) -> Response {
    Redirect::to(&format!("/styles/{sid}")).into_response()
}
fn compile(state: &WebState, sid: &str) -> Result<()> {
    let mut style = state.app.root.load_style(sid)?;
    style.status = "compiling".into();
    state.app.root.save_style(&style)?;
    let service = state.app.styles.clone();
    let sid = sid.to_owned();
    tokio::spawn(async move {
        if let Err(e) = service.compile(&sid, CancellationToken::new()).await {
            eprintln!("style {sid}: {e}");
        }
    });
    Ok(())
}
async fn index(State(state): State<WebState>) -> WebResult<Response> {
    state.html(
        "styles.html",
        json!({"styles":state.app.root.list_styles()?,"batches":state.app.batches.list()}),
    )
}
#[derive(Deserialize)]
struct New {
    name: String,
    prompt: String,
}
async fn new(State(state): State<WebState>, TextForm(form): TextForm<New>) -> WebResult<Response> {
    let style = state.app.styles.create_text(&form.name, &form.prompt)?;
    compile(&state, &style.id)?;
    Ok(redirect(&style.id))
}
#[derive(Deserialize)]
struct Name {
    name: String,
}
async fn from_photo(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    TextForm(form): TextForm<Name>,
) -> WebResult<Response> {
    let style = state.app.styles.create_photo(&form.name, &pid)?;
    compile(&state, &style.id)?;
    Ok(redirect(&style.id))
}
async fn show(State(state): State<WebState>, Path(sid): Path<String>) -> WebResult<Response> {
    let style = state.app.root.load_style(&sid)?;
    let dir = state.app.root.style_dir(&sid)?;
    let photos = state
        .app
        .root
        .list_photos()?
        .iter()
        .map(|m| {
            let mut p = json!(m);
            p["thumb"] = json!(pc_core::store::current_version(m)?.file);
            Ok(p)
        })
        .collect::<Result<Vec<_>>>()?;
    state.html("style.html",json!({"style":style,"script":std::fs::read_to_string(dir.join("style.py")).or_else(|_| std::fs::read_to_string(dir.join("style.json"))).ok(),"has_test":dir.join("style_test.png").is_file(),"has_lut":dir.join("style.cube").is_file(),"settings":Settings::from_style(&style),"log":state.app.styles.log_lines(&sid),"photos":photos}))
}
async fn status(State(state): State<WebState>, Path(sid): Path<String>) -> WebResult<Response> {
    let style = state.app.root.load_style(&sid)?;
    let mut response = state.html(
        "_style_status.html",
        json!({"style":style,"log":state.app.styles.log_lines(&sid)}),
    )?;
    if style.status != "compiling" {
        response
            .headers_mut()
            .insert("hx-refresh", HeaderValue::from_static("true"));
    }
    Ok(response)
}
async fn recompile(State(state): State<WebState>, Path(sid): Path<String>) -> WebResult<Response> {
    if state.app.root.load_style(&sid)?.status != "compiling" {
        compile(&state, &sid)?;
    }
    Ok(redirect(&sid))
}
#[derive(Deserialize)]
struct Kind {
    kind: String,
}
async fn kind(
    State(state): State<WebState>,
    Path(sid): Path<String>,
    TextForm(form): TextForm<Kind>,
) -> WebResult<Response> {
    state.app.styles.set_kind(&sid, &form.kind)?;
    Ok(redirect(&sid))
}
#[derive(Deserialize)]
struct Config {
    harmonize: Option<String>,
    #[serde(default = "strength")]
    harmonize_strength: f64,
    qa: Option<String>,
    #[serde(default = "threshold")]
    qa_threshold: u8,
    #[serde(default = "attempts")]
    qa_attempts: u8,
}
fn strength() -> f64 {
    0.6
}
fn threshold() -> u8 {
    7
}
fn attempts() -> u8 {
    2
}
async fn settings(
    State(state): State<WebState>,
    Path(sid): Path<String>,
    TextForm(form): TextForm<Config>,
) -> WebResult<Response> {
    state.app.styles.set_settings(
        &sid,
        Settings {
            harmonize: form.harmonize.as_deref() == Some("1"),
            harmonize_strength: (form.harmonize_strength * 100.0).round_ties_even() / 100.0,
            qa: form.qa.as_deref() == Some("1"),
            qa_threshold: form.qa_threshold,
            qa_attempts: form.qa_attempts,
        },
    )?;
    Ok(redirect(&sid))
}
async fn bake(State(state): State<WebState>, Path(sid): Path<String>) -> WebResult<Response> {
    let _guard = state.app.styles.lock(&sid)?;
    let mut style = state.app.root.load_style(&sid)?;
    let info = state
        .app
        .styles
        .bake_lut(&style, CancellationToken::new())
        .await?;
    style.extra.insert("lut".into(), info);
    state.app.root.save_style(&style)?;
    Ok(redirect(&sid))
}
async fn lut(State(state): State<WebState>, Path(sid): Path<String>) -> WebResult<Response> {
    let style = state.app.root.load_style(&sid)?;
    let bytes = tokio::fs::read(state.app.root.style_dir(&sid)?.join("style.cube")).await?;
    let name = style
        .name
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_".contains(*c))
        .collect::<String>();
    let filename = format!(
        "{}.cube",
        if name.trim().is_empty() {
            sid.as_str()
        } else {
            name.trim()
        }
    );
    let disposition = format!(
        "attachment; filename*=UTF-8''{}",
        percent_encoding::utf8_percent_encode(&filename, percent_encoding::NON_ALPHANUMERIC)
    );
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain"),
            (header::CONTENT_DISPOSITION, disposition.as_str()),
        ],
        bytes,
    )
        .into_response())
}
async fn delete(State(state): State<WebState>, Path(sid): Path<String>) -> WebResult<Response> {
    let _guard = state.app.styles.lock(&sid)?;
    std::fs::remove_dir_all(state.app.root.style_dir(&sid)?)?;
    Ok(Redirect::to("/styles").into_response())
}
async fn image(
    State(state): State<WebState>,
    Path((sid, name)): Path<(String, String)>,
) -> WebResult<Response> {
    let dir = std::fs::canonicalize(state.app.root.style_dir(&sid)?)?;
    let path = std::fs::canonicalize(dir.join(name))?;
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
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        tokio::fs::read(path).await?,
    )
        .into_response())
}
async fn apply(State(state): State<WebState>, request: Request) -> WebResult<Response> {
    let multipart = request
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.starts_with("multipart/form-data"));
    let (mut fields, mut files) = (Vec::new(), Vec::new());
    if multipart {
        let mut form = Multipart::from_request(request, &state)
            .await
            .map_err(|e| Error::BadInput(e.to_string()))?;
        while let Some(field) = form
            .next_field()
            .await
            .map_err(|e| Error::BadInput(e.to_string()))?
        {
            let key = field.name().unwrap_or("").to_owned();
            if key == "files" {
                let name = field.file_name().unwrap_or("").to_owned();
                if !name.is_empty() {
                    files.push((
                        name,
                        field
                            .bytes()
                            .await
                            .map_err(|e| Error::BadInput(e.to_string()))?,
                    ));
                }
            } else {
                fields.push((
                    key,
                    field
                        .text()
                        .await
                        .map_err(|e| Error::BadInput(e.to_string()))?,
                ));
            }
        }
    } else {
        let Form(form) = Form::<Vec<(String, String)>>::from_request(request, &state)
            .await
            .map_err(|e| Error::BadInput(e.to_string()))?;
        fields = form;
    }
    let sid = fields
        .iter()
        .find(|(k, _)| k == "style_id")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let style = state.app.root.load_style(sid)?;
    if style.status != "ready" {
        return Err(Error::BadInput("Стиль ещё не готов".into()).into());
    }
    let mut pids: Vec<String> = fields
        .iter()
        .filter(|(k, _)| k == "photo_ids")
        .map(|(_, v)| v.clone())
        .collect();
    let root = state.app.root.clone();
    let results = tokio::task::spawn_blocking(move || {
        root.import_uploads(
            files
                .iter()
                .map(|(name, b)| (name.as_str(), std::io::Cursor::new(b))),
        )
    })
    .await
    .map_err(|e| Error::Image(e.to_string()))??;
    pids.extend(results.iter().filter_map(|r| r.photo_id.clone()));
    let batch = if pids.is_empty() {
        if results.is_empty() {
            return Err(Error::BadInput("Не выбрано ни одного фото".into()).into());
        }
        None
    } else {
        Some(state.app.batches.start(
            sid,
            &pids,
            fields.iter().any(|(k, v)| k == "from_original" && v == "1"),
        )?)
    };
    let bid = batch.map(|b| b.lock().unwrap().id.clone());
    if !results.is_empty() {
        let id = state.reports.save(UploadReport {
            results,
            batch_id: bid,
        });
        return Ok(Redirect::to(&format!("/uploads/{id}")).into_response());
    }
    Ok(Redirect::to(&format!("/batches/{}", bid.unwrap())).into_response())
}
async fn batch(State(state): State<WebState>, Path(bid): Path<String>) -> WebResult<Response> {
    let batch = state
        .app
        .batches
        .get(&bid)
        .ok_or_else(|| Error::NotFound("Пакет не найден (сервер перезапускался?)".into()))?
        .lock()
        .unwrap()
        .clone();
    state.html(
        "batch.html",
        json!({"style":state.app.root.load_style(&batch.style_id)?,"batch":batch}),
    )
}
async fn batch_items(
    State(state): State<WebState>,
    Path(bid): Path<String>,
) -> WebResult<Response> {
    let batch = state
        .app
        .batches
        .get(&bid)
        .ok_or_else(|| Error::NotFound("batch".into()))?
        .lock()
        .unwrap()
        .clone();
    state.html("_batch_items.html", json!({"batch":batch}))
}
