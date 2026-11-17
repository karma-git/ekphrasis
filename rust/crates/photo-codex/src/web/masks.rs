use super::form::TextForm;
use super::routes::{WebResult, WebState};
use axum::extract::{Multipart, Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine;
use pc_core::jobs::JobRef;
use pc_core::Error;
use pc_masks::operations::{self, BackgroundSpec, EraseSpec};
use serde::Deserialize;
use serde_json::json;

pub fn routes() -> Router<WebState> {
    Router::new()
        .route("/mask/warm", post(warm))
        .route("/p/{pid}/mask/people", post(people))
        .route("/p/{pid}/mask/erase", post(erase))
        .route("/p/{pid}/mask/background", post(background))
}

async fn warm(State(state): State<WebState>) -> Response {
    tokio::task::spawn_blocking(move || {
        if let Err(e) = state.app.segmenter.warm() {
            eprintln!("masks: {e}");
        }
    });
    Json(json!({"ok":true})).into_response()
}

#[derive(Deserialize)]
struct Version {
    n: u32,
}
async fn people(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    TextForm(form): TextForm<Version>,
) -> WebResult<Response> {
    let result=tokio::task::spawn_blocking(move || {
        let meta=state.app.root.load_meta(&pid)?;
        let base=pc_core::store::version(&meta,form.n)?;
        let im=pc_imaging::preview::preview_base(&state.app.root.photo_dir(&pid)?.join(&base.file))?;
        let (labels,people)=pc_masks::segment::people_instances(state.app.segmenter.as_ref(),&im,None)?;
        let mut buffer=std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(labels).write_to(&mut buffer,image::ImageFormat::Png).map_err(|e|Error::Image(e.to_string()))?;
        Ok::<_,Error>(json!({"labels":format!("data:image/png;base64,{}",base64::engine::general_purpose::STANDARD.encode(buffer.into_inner())),"people":people,"size":[im.width(),im.height()]}))
    }).await.map_err(|e|Error::Image(e.to_string()))??;
    Ok(Json(result).into_response())
}

fn job_response(state: &WebState, pid: &str, job: JobRef) -> WebResult<Response> {
    let snapshot = job.lock().unwrap().clone();
    if snapshot.message == pc_core::error::BUSY_MESSAGE {
        return Err(Error::Busy.into());
    }
    state.html(
        "_status.html",
        json!({"meta":state.app.root.load_meta(pid)?,"job":snapshot}),
    )
}

async fn erase(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    mut multipart: Multipart,
) -> WebResult<Response> {
    if state.app.jobs.photo_busy(&pid) {
        return Err(Error::Busy.into());
    }
    let mut fields = std::collections::HashMap::new();
    let (mut mask, mut keep) = (None, None);
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| Error::BadInput(e.to_string()))?
    {
        let name = field.name().unwrap_or("").to_owned();
        if name == "mask" || name == "keep" {
            if field.file_name().is_some_and(|s| !s.is_empty()) {
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|e| Error::BadInput(e.to_string()))?;
                if name == "mask" {
                    mask = Some(bytes);
                } else {
                    keep = Some(bytes);
                }
            }
        } else {
            fields.insert(
                name,
                field
                    .text()
                    .await
                    .map_err(|e| Error::BadInput(e.to_string()))?,
            );
        }
    }
    let n = fields
        .get("n")
        .ok_or_else(|| Error::BadInput("n is required".into()))?
        .parse::<u32>()
        .map_err(|_| Error::BadInput("bad n".into()))?;
    let size = operations::source_size(&state.app.jobs, &pid, Some(n))?;
    let mask = pc_masks::editing::read_mask(
        &mask.ok_or_else(|| Error::BadInput("mask is required".into()))?,
        size,
    )?;
    let keep = keep
        .map(|bytes| pc_masks::editing::read_mask(&bytes, size))
        .transpose()?;
    let spec = EraseSpec {
        base: Some(n),
        mask,
        keep,
        engine: fields.remove("engine").unwrap_or("lama".into()),
        hint: fields.remove("hint").unwrap_or_default(),
        people: fields
            .get("people")
            .map(|n| n.parse())
            .transpose()
            .map_err(|_| Error::BadInput("bad people count".into()))?
            .unwrap_or(0),
    };
    let job = operations::start_erase(
        &state.app.jobs,
        state.app.segmenter.clone(),
        state.app.runner.clone(),
        &pid,
        spec,
    )?;
    job_response(&state, &pid, job)
}

#[derive(Deserialize)]
struct Background {
    n: u32,
    #[serde(default = "transparent")]
    mode: String,
    #[serde(default = "white")]
    color: String,
    #[serde(default = "fifty")]
    blur: u32,
}
fn transparent() -> String {
    "transparent".into()
}
fn white() -> String {
    "#ffffff".into()
}
fn fifty() -> u32 {
    50
}
async fn background(
    State(state): State<WebState>,
    Path(pid): Path<String>,
    TextForm(form): TextForm<Background>,
) -> WebResult<Response> {
    let job = operations::start_background(
        &state.app.jobs,
        state.app.segmenter.clone(),
        &pid,
        BackgroundSpec {
            base: Some(form.n),
            mode: form.mode,
            color: form.color,
            blur: form.blur,
        },
    )?;
    job_response(&state, &pid, job)
}
