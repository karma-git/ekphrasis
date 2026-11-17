use axum::extract::{Form, Path, Query, State};
use axum::http::{header, HeaderValue};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use pc_core::store::version;
use pc_core::{Error, Result};
use pc_imaging::ops::{parse_ops, parse_ops_str};
use pc_imaging::{adjust, export, preview, smart, tools};
use serde::Deserialize;
use serde_json::{json, Value};

use super::form::TextForm;
use super::routes::{WebResult, WebState};

pub fn routes() -> Router<WebState> {
    Router::new()
        .route("/p/{pid}/tools/preview", get(preview_image))
        .route("/p/{pid}/tools/auto", get(auto))
        .route("/p/{pid}/tools/smartcrop", post(smartcrop))
        .route("/p/{pid}/tools/apply", post(apply))
        .route("/p/{pid}/export/{n}", get(export_image))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> WebResult<T> {
    Ok(tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Image(e.to_string()))??)
}

fn preview_base(state: &WebState, pid: &str, n: u32) -> Result<image::DynamicImage> {
    let meta = state.app.root.load_meta(pid)?;
    let base = version(&meta, n)?;
    preview::preview_base(&state.app.root.photo_dir(pid)?.join(&base.file))
}

#[derive(Deserialize)]
struct Preview {
    n: u32,
    #[serde(default = "empty_object")]
    adj: String,
}
fn empty_object() -> String {
    "{}".into()
}
async fn preview_image(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    Query(query): Query<Preview>,
) -> WebResult<Response> {
    let bytes = blocking(move || {
        let adj: Value =
            serde_json::from_str(&query.adj).map_err(|e| Error::BadInput(e.to_string()))?;
        let ops = parse_ops(&json!({"adj":adj}))?;
        let im = adjust::adjust_image(preview_base(&state, &pid, query.n)?, &ops.adj);
        export::encode(
            &image::DynamicImage::ImageRgb8(im.to_rgb8()),
            export::Format::Jpeg,
            88,
            None,
        )
    })
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
struct VersionQuery {
    n: u32,
}
async fn auto(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    Query(query): Query<VersionQuery>,
) -> WebResult<Response> {
    let adj =
        blocking(move || Ok(smart::auto_adjust(&preview_base(&state, &pid, query.n)?).to_json()))
            .await?;
    Ok(Json(adj).into_response())
}

#[derive(Deserialize)]
struct Smartcrop {
    n: u32,
    aspect: f64,
    #[serde(default = "empty_object")]
    ops: String,
}
async fn smartcrop(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    TextForm(form): TextForm<Smartcrop>,
) -> WebResult<Response> {
    if !form.aspect.is_finite() || form.aspect <= 0.05 || form.aspect >= 20.0 {
        return Err(Error::BadInput("bad aspect".into()).into());
    }
    let value = blocking(move || {
        let ops = parse_ops_str(&form.ops)?;
        let crop = smart::smart_crop(&preview_base(&state, &pid, form.n)?, &ops, form.aspect);
        Ok(json!({"x":crop.x,"y":crop.y,"w":crop.w,"h":crop.h}))
    })
    .await?;
    Ok(Json(value).into_response())
}

#[derive(Deserialize)]
struct Apply {
    n: u32,
    ops: String,
}
async fn apply(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    Form(form): Form<Apply>,
) -> WebResult<Response> {
    let ops = parse_ops_str(&form.ops)?;
    let redirect = format!("/p/{pid}");
    blocking(move || {
        tools::apply(
            &state.app.root,
            state.app.jobs.locks(),
            &pid,
            Some(form.n),
            &ops,
        )
    })
    .await?;
    Ok(Redirect::to(&redirect).into_response())
}

#[derive(Deserialize)]
struct Export {
    #[serde(default = "default_format")]
    fmt: String,
    #[serde(default = "default_quality")]
    q: i64,
    #[serde(default, deserialize_with = "optional_side")]
    max_side: Option<u32>,
}
fn optional_side<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<u32>, D::Error> {
    let value = Option::<String>::deserialize(deserializer)?;
    value
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.parse().map_err(serde::de::Error::custom))
        .transpose()
}
fn default_format() -> String {
    "jpeg".into()
}
fn default_quality() -> i64 {
    92
}
async fn export_image(
    State(state): State<WebState>,
    Path((pid, n)): Path<(String, u32)>,
    Query(query): Query<Export>,
) -> WebResult<Response> {
    let (bytes, filename, mime) = blocking(move || {
        let format = match query.fmt.as_str() {
            "jpeg" => export::Format::Jpeg,
            "webp" => export::Format::Webp,
            "png" => export::Format::Png,
            _ => return Err(Error::BadInput("fmt must be jpeg, webp or png".into())),
        };
        let (meta, _, image) = tools::open_version(&state.app.root, &pid, Some(n))?;
        let bytes = export::encode(
            &image,
            format,
            query.q.clamp(1, 100) as u8,
            query.max_side.filter(|n| *n > 0),
        )?;
        let stem = meta
            .name
            .rsplit_once('.')
            .map_or(meta.name.as_str(), |(stem, _)| stem);
        let side = query
            .max_side
            .filter(|n| *n > 0)
            .map_or(String::new(), |n| format!("-{n}"));
        Ok((
            bytes,
            format!("{stem}-v{n}{side}{}", format.extension()),
            format.mime(),
        ))
    })
    .await?;
    let mut response = bytes.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    let value = format!(
        "attachment; filename*=UTF-8''{}",
        percent_encoding::utf8_percent_encode(&filename, percent_encoding::NON_ALPHANUMERIC)
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&value).map_err(|e| Error::BadInput(e.to_string()))?,
    );
    Ok(response)
}
