//! Per-photo operations used by both CLI and HTTP handlers.
use crate::editing::{codex_fill, coverage, lama_fill, remove_background};
use crate::runtime::Segmenter;
use image::GrayImage;
use lumo_codex::runner::{CodexRunner, Log, Role};
use lumo_core::jobs::{JobCtx, JobRef, JobRegistry};
use lumo_core::store::{current_version, version};
use lumo_core::{Error, Result};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub struct EraseSpec {
    pub base: Option<u32>,
    pub engine: String,
    pub hint: String,
    pub people: u32,
    pub mask: GrayImage,
    pub keep: Option<GrayImage>,
}
pub struct BackgroundSpec {
    pub base: Option<u32>,
    pub mode: String,
    pub color: String,
    pub blur: u32,
}

async fn monitor(ctx: JobCtx, cancel: CancellationToken) {
    loop {
        if ctx.cancelled() {
            cancel.cancel();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

pub fn start_erase(
    jobs: &Arc<JobRegistry>,
    model: Arc<dyn Segmenter>,
    runner: Arc<dyn CodexRunner>,
    pid: &str,
    spec: EraseSpec,
) -> Result<JobRef> {
    if !["lama", "codex", "provider"].contains(&spec.engine.as_str()) {
        return Err(Error::BadInput("bad erase engine".into()));
    }
    let generative = spec.engine != "lama";
    if generative {
        if spec.engine == "codex" && !runner.is_codex(Role::Image) {
            return Err(Error::Provider("Codex is not the selected image provider. Use the provider engine to send the crop to the configured backend.".into()));
        }
        runner.validate(Role::Image)?;
    }
    if coverage(&spec.mask) < 0.0001 {
        return Err(Error::BadInput(
            "Маска пустая — закрасьте, что убрать".into(),
        ));
    }
    if jobs.photo_busy(pid) {
        return Err(Error::Busy);
    }
    let root = jobs.root().clone();
    let what = if spec.people > 0 {
        format!("{} чел.", spec.people)
    } else {
        "выделенное".into()
    };
    let prompt = if generative {
        format!(
            "Стереть {what} (AI, только по маске){}",
            if spec.hint.trim().is_empty() {
                String::new()
            } else {
                format!(": {}", spec.hint.trim())
            }
        )
    } else {
        format!("Стереть {what} (LaMa, локально)")
    };
    let title = if generative {
        "AI дорисовывает…"
    } else {
        "LaMa стирает…"
    };
    jobs.start(
        pid,
        &prompt,
        title,
        spec.base,
        Box::new(move |ctx, meta, base, out| {
            let dir = root.photo_dir(&meta.id)?;
            let image = root.version_image(&meta.id, &base.file)?;
            let (result, reply) = if generative {
                let cancel = CancellationToken::new();
                let sink = ctx.clone();
                let log: Log = Arc::new(move |line| sink.log(line));
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                runtime.block_on(async {
                    let watcher = tokio::spawn(monitor(ctx.clone(), cancel.clone()));
                    let result = codex_fill(
                        runner.as_ref(),
                        &dir,
                        &image,
                        &spec.mask,
                        &spec.hint,
                        spec.keep.as_ref(),
                        (cancel, Some(log)),
                    )
                    .await;
                    watcher.abort();
                    result
                })?
            } else {
                (
                    lama_fill(
                        model.as_ref(),
                        &image,
                        &spec.mask,
                        spec.keep.as_ref(),
                        Some(&|line| ctx.log(line)),
                    )?,
                    "Стёрто локально через LaMa".into(),
                )
            };
            if ctx.cancelled() {
                return Err(Error::Cancelled("Отменено".into()));
            }
            result
                .save_with_format(dir.join(out), image::ImageFormat::Png)
                .map_err(|e| Error::Image(e.to_string()))?;
            let mut extra = lumo_core::meta::Extra::new();
            extra.insert(
                "mode".into(),
                serde_json::json!(format!("erase-{}", spec.engine)),
            );
            extra.insert(
                "mask_coverage".into(),
                serde_json::json!((coverage(&spec.mask) * 10000.0).round_ties_even() / 10000.0),
            );
            Ok((reply, extra))
        }),
    )
}

pub fn start_background(
    jobs: &Arc<JobRegistry>,
    model: Arc<dyn Segmenter>,
    pid: &str,
    spec: BackgroundSpec,
) -> Result<JobRef> {
    if spec.mode == "color" {
        crate::editing::background_color(&spec.color)?;
    }
    let prompt = match spec.mode.as_str() {
        "transparent" => "Удалить фон (прозрачный)".into(),
        "color" => format!("Заменить фон на цвет {}", spec.color),
        "blur" => format!("Размыть фон ({}%)", spec.blur),
        _ => return Err(Error::BadInput("bad mode".into())),
    };
    if jobs.photo_busy(pid) {
        return Err(Error::Busy);
    }
    let root = jobs.root().clone();
    jobs.start(
        pid,
        &prompt,
        "Отделяю объект от фона…",
        spec.base,
        Box::new(move |ctx, meta, base, out| {
            let dir = root.photo_dir(&meta.id)?;
            let image = root.version_image(&meta.id, &base.file)?;
            let out_image = remove_background(
                model.as_ref(),
                &image,
                &spec.mode,
                &spec.color,
                spec.blur,
                Some(&|line| ctx.log(line)),
            )?;
            if ctx.cancelled() {
                return Err(Error::Cancelled("Отменено".into()));
            }
            out_image
                .save_with_format(dir.join(out), image::ImageFormat::Png)
                .map_err(|e| Error::Image(e.to_string()))?;
            let mut extra = lumo_core::meta::Extra::new();
            extra.insert(
                "mode".into(),
                serde_json::json!(format!("bg-{}", spec.mode)),
            );
            Ok(("Готово локально (IS-Net)".into(), extra))
        }),
    )
}

pub fn source_size(jobs: &JobRegistry, pid: &str, base: Option<u32>) -> Result<(u32, u32)> {
    let meta = jobs.root().load_meta(pid)?;
    let version = match base {
        Some(n) => version(&meta, n)?,
        None => current_version(&meta)?,
    };
    if version.file == lumo_core::reference::REFERENCE_FILE {
        return Ok(meta.size);
    }
    image::image_dimensions(jobs.root().version_path(pid, &version.file)?)
        .map_err(|e| Error::Image(e.to_string()))
}
