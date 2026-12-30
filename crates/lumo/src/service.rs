//! Operations shared by the CLI, MCP and the Mac app (design §3.3).
//!
//! Every function is blocking: callers in async code wrap it in `spawn_blocking`.

use image::{DynamicImage, GrayImage, RgbaImage};
use lumo_core::jobs::JobRef;
use lumo_core::meta::{PhotoMeta, StyleMeta};
use lumo_core::store::version;
use lumo_core::upload::UploadResult;
use lumo_core::{Error, Result};
use lumo_imaging::ops::{Adj, Crop, Ops};
use lumo_imaging::{adjust, export as encode, preview, smart, tools};
use lumo_masks::operations::{self, BackgroundSpec, EraseSpec};
use lumo_masks::segment::Component;
use lumo_styles::service::Settings;

use crate::app::App;

pub use lumo_imaging::export::Format;

/// The working copy (≤1600 px) of version `n` that previews, auto and smart crop use.
pub fn preview_base(app: &App, pid: &str, n: u32) -> Result<DynamicImage> {
    let meta = app.root.load_meta(pid)?;
    let base = version(&meta, n)?;
    if base.file == lumo_core::reference::REFERENCE_FILE {
        return Ok(lumo_imaging::geometry::fit_long_side(
            app.root.version_image(pid, &base.file)?,
            preview::PREVIEW_SIDE,
        ));
    }
    preview::preview_base(&app.root.version_path(pid, &base.file)?)
}

/// Light and colour applied to the working copy, as RGB without alpha (alpha is opaque).
pub fn preview_image(app: &App, pid: &str, n: u32, adj: &Adj) -> Result<DynamicImage> {
    let im = adjust::adjust_image(preview_base(app, pid, n)?, adj);
    Ok(DynamicImage::ImageRgb8(im.to_rgb8()))
}

/// Same as [`preview_image`], as RGBA pixels for the GUI.
pub fn preview_rgba(app: &App, pid: &str, n: u32, adj: &Adj) -> Result<RgbaImage> {
    Ok(preview_image(app, pid, n, adj)?.to_rgba8())
}

/// Automatic exposure, white balance and contrast for version `n`.
pub fn auto_adj(app: &App, pid: &str, n: u32) -> Result<Adj> {
    Ok(smart::auto_adjust(&preview_base(app, pid, n)?))
}

/// Smart crop window (in working-copy coordinates, as the web returns it).
pub fn smart_crop(app: &App, pid: &str, n: u32, ops: &Ops, aspect: f64) -> Result<Crop> {
    if !aspect.is_finite() || aspect <= 0.05 || aspect >= 20.0 {
        return Err(Error::BadInput("bad aspect".into()));
    }
    Ok(smart::smart_crop(&preview_base(app, pid, n)?, ops, aspect))
}

/// Render `ops` on full-size version `n` and save the result as a new version.
pub fn apply_tools(app: &App, pid: &str, n: u32, ops: &Ops) -> Result<PhotoMeta> {
    tools::apply(&app.root, app.jobs.locks(), pid, Some(n), ops)
}

/// Apply a recipe or edit an existing stack with this library's model provider.
pub fn apply_recipe(app: &App, pid: &str, edit: tools::RecipeEdit<'_>) -> Result<PhotoMeta> {
    tools::apply_recipe(
        &app.root,
        app.jobs.locks(),
        pid,
        edit,
        app.styles.resolve_mask.as_ref(),
    )
}

/// Accept both the legacy manual controls and v3 recipe objects on every tools surface.
pub fn apply_operations(
    app: &App,
    pid: &str,
    base: Option<u32>,
    raw: &serde_json::Value,
) -> Result<(PhotoMeta, serde_json::Value)> {
    if raw.get("ops").is_some() {
        let meta = apply_recipe(app, pid, tools::RecipeEdit::New { base, recipe: raw })?;
        Ok((meta, raw.clone()))
    } else {
        let ops = lumo_imaging::ops::parse_ops(raw)?;
        let meta = tools::apply(&app.root, app.jobs.locks(), pid, base, &ops)?;
        Ok((meta, ops.to_json()))
    }
}

/// Compare file timestamps with each other, keeping filesystem time granularity.
pub fn recipe_timestamp(dir: &std::path::Path) -> Option<std::time::SystemTime> {
    let meta = dir
        .join(lumo_codex::runner::EDIT_RECIPE)
        .symlink_metadata()
        .ok()?;
    meta.is_file().then(|| meta.modified().ok()).flatten()
}

/// Capture a precise one-off recipe before the runner removes its scratch
/// file. Exclude stale files and generated-image fallback runs.
pub fn edit_metadata(
    dir: &std::path::Path,
    output: &str,
    previous: Option<std::time::SystemTime>,
    rendered: Option<&serde_json::Value>,
) -> lumo_core::meta::Extra {
    let mut extra = lumo_core::meta::Extra::new();
    if let Some(recipe) = rendered {
        extra.insert("recipe".into(), recipe.clone());
        return extra;
    }
    let path = dir.join(lumo_codex::runner::EDIT_RECIPE);
    if recipe_timestamp(dir).is_some_and(|t| Some(t) != previous) && dir.join(output).is_file() {
        if let Ok(recipe) = lumo_imaging::recipe::Recipe::load(&path) {
            extra.insert("recipe".into(), recipe.snapshot());
        }
    }
    extra
}

/// An encoded export and its suggested file name.
pub struct Exported {
    pub version: u32,
    pub bytes: Vec<u8>,
    pub filename: String,
    pub format: Format,
}

#[derive(Clone, Copy, Debug)]
pub struct ExportOptions {
    pub format: Format,
    pub quality: u8,
    pub max_side: Option<u32>,
    pub strip_metadata: bool,
}

/// Encode version `n` with its original EXIF, leaving the version tree untouched.
pub fn export(
    app: &App,
    pid: &str,
    n: u32,
    format: Format,
    quality: u8,
    max_side: Option<u32>,
) -> Result<Exported> {
    export_photo(
        app,
        pid,
        Some(n),
        ExportOptions {
            format,
            quality,
            max_side: max_side.filter(|n| *n > 0),
            strip_metadata: false,
        },
    )
}

/// Shared CLI, MCP and Mac export path. Stripping never reads the EXIF sidecar.
pub fn export_photo(
    app: &App,
    pid: &str,
    version: Option<u32>,
    options: ExportOptions,
) -> Result<Exported> {
    export_with_overlay(app, pid, version, options, None)
}

/// Export the shown version with an optional draft drawn on its clean parent.
/// Use the shown version for the filename even when the parent supplies the pixels.
pub fn export_with_overlay(
    app: &App,
    pid: &str,
    version: Option<u32>,
    options: ExportOptions,
    overlay: Option<(u32, &lumo_imaging::hud::Hud)>,
) -> Result<Exported> {
    let ExportOptions {
        format,
        quality,
        max_side,
        strip_metadata,
    } = options;
    let base = overlay.map(|(base, _)| base).or(version);
    let (meta, source, image) = tools::open_version(&app.root, pid, base)?;
    let (image, suffix) = match overlay {
        Some((_, hud)) => (hud.apply_in(Some(&app.root), image)?, "-ps5"),
        None => (image, ""),
    };
    let n = version.unwrap_or(source.n);
    let exif = if strip_metadata {
        None
    } else {
        app.root.photo_exif(pid)?
    };
    let bytes = encode::encode_with_exif(&image, format, quality, max_side, exif)?;
    let stem = meta
        .name
        .rsplit_once('.')
        .map_or(meta.name.as_str(), |(stem, _)| stem);
    let side = max_side.map_or(String::new(), |n| format!("-{n}"));
    Ok(Exported {
        version: n,
        bytes,
        filename: format!("{stem}-v{n}{suffix}{side}{}", format.extension()),
        format,
    })
}

/// `jpeg`, `webp` or `png`.
pub fn parse_format(name: &str) -> Result<Format> {
    match name {
        "jpeg" => Ok(Format::Jpeg),
        "webp" => Ok(Format::Webp),
        "png" => Ok(Format::Png),
        _ => Err(Error::BadInput("fmt must be jpeg, webp or png".into())),
    }
}

/// Read files from disk as `(file name, bytes)` pairs for import.
pub fn read_files(paths: &[std::path::PathBuf]) -> Result<Vec<(String, Vec<u8>)>> {
    paths
        .iter()
        .map(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Ok((name, std::fs::read(p)?))
        })
        .collect()
}

/// Import files given as `(name, bytes)`; a bad file is reported and does not stop the rest.
pub fn import_files(app: &App, files: &[(String, Vec<u8>)]) -> Result<Vec<UploadResult>> {
    let mut results = Vec::new();
    for (name, bytes) in files.iter().filter(|(name, _)| !name.is_empty()) {
        results.extend(
            app.root
                .import_uploads([(name.as_str(), std::io::Cursor::new(bytes))])?,
        );
    }
    Ok(results)
}

/// Register one original in place, without storing a second image.
pub fn reference_photo(app: &App, path: &std::path::Path) -> Result<UploadResult> {
    let photo_id = app.root.import_reference(path)?;
    Ok(UploadResult {
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        status: if photo_id.is_some() {
            "referenced"
        } else {
            "invalid"
        }
        .into(),
        photo_id,
    })
}

/// Import files from disk.
pub fn import_paths(app: &App, paths: &[std::path::PathBuf]) -> Result<Vec<UploadResult>> {
    import_files(app, &read_files(paths)?)
}

/// People found on the working copy of version `n`.
pub struct People {
    /// Pixel value = person id (0 = nobody), working-copy size.
    pub labels: GrayImage,
    pub people: Vec<Component>,
    pub size: (u32, u32),
}

pub fn people(app: &App, pid: &str, n: u32) -> Result<People> {
    people_logged(app, pid, n, None)
}

/// [`people`] with progress lines (model download) sent to `log`.
pub fn people_logged(
    app: &App,
    pid: &str,
    n: u32,
    log: lumo_masks::runtime::Log<'_>,
) -> Result<People> {
    let im = preview_base(app, pid, n)?;
    let (labels, people) = lumo_masks::segment::people_instances(app.segmenter.as_ref(), &im, log)?;
    Ok(People {
        labels,
        people,
        size: (im.width(), im.height()),
    })
}

/// Full size of version `n`, the size masks are scaled to before erasing.
pub fn source_size(app: &App, pid: &str, n: u32) -> Result<(u32, u32)> {
    operations::source_size(&app.jobs, pid, Some(n))
}

/// Start filling the masked area (LaMa or Codex) as a photo job.
pub fn start_erase(app: &App, pid: &str, spec: EraseSpec) -> Result<JobRef> {
    if app.jobs.photo_busy(pid) {
        return Err(Error::Busy);
    }
    let job = operations::start_erase(
        &app.jobs,
        app.segmenter.clone(),
        app.runner.clone(),
        pid,
        spec,
    )?;
    refuse_busy(job)
}

/// Start replacing the background (transparent, colour or blur) as a photo job.
pub fn start_background(app: &App, pid: &str, spec: BackgroundSpec) -> Result<JobRef> {
    refuse_busy(operations::start_background(
        &app.jobs,
        app.segmenter.clone(),
        pid,
        spec,
    )?)
}

/// `JobRegistry::start` reports a busy photo as an error job; callers want `Error::Busy`.
pub fn refuse_busy(job: JobRef) -> Result<JobRef> {
    if job.lock().unwrap().message == lumo_core::error::BUSY_MESSAGE {
        return Err(Error::Busy);
    }
    Ok(job)
}

/// What applying a style started: the import report for new files and the batch, if any.
pub struct StyleApplied {
    pub results: Vec<UploadResult>,
    pub batch_id: Option<String>,
}

/// Import `files`, then start a batch of style `sid` over `pids` plus the imported photos.
/// Must run inside a tokio runtime: batch items are tokio tasks.
pub fn apply_style(
    app: &App,
    sid: &str,
    pids: &[String],
    files: &[(String, Vec<u8>)],
    from_original: bool,
) -> Result<StyleApplied> {
    let style = app.root.load_style(sid)?;
    if style.status != "ready" {
        return Err(Error::BadInput("Стиль ещё не готов".into()));
    }
    let results = import_files(app, files)?;
    let mut pids = pids.to_vec();
    pids.extend(results.iter().filter_map(|r| r.photo_id.clone()));
    if pids.is_empty() {
        if results.is_empty() {
            return Err(Error::BadInput("Не выбрано ни одного фото".into()));
        }
        return Ok(StyleApplied {
            results,
            batch_id: None,
        });
    }
    // Gallery and style editor test larger series before committing the rest.
    let batch = app
        .batches
        .start_with_test(sid, &pids, from_original, pids.len() > 3)?;
    let batch_id = Some(batch.lock().unwrap().id.clone());
    Ok(StyleApplied { results, batch_id })
}

/// Mark style `sid` as compiling and compile it in a tokio task (needs a tokio runtime).
pub fn start_compile(app: &App, sid: &str) -> Result<()> {
    app.styles.start_compile(sid, true)
}

/// Bake `style.cube` from the style recipe and record the result in the style.
pub async fn bake_lut(app: &App, sid: &str) -> Result<()> {
    let _guard = app.styles.lock(sid)?;
    let mut style = app.root.load_style(sid)?;
    let info = app.styles.bake_lut(&style)?;
    style.extra.insert("lut".into(), info);
    app.root.save_style(&style)?;
    app.styles.bump();
    Ok(())
}

/// Rename style `sid` and replace its steps; changed steps start a recompile.
/// Returns `true` when a recompile was started.
pub fn edit_style(app: &App, sid: &str, name: &str, steps: &str) -> Result<bool> {
    let (_, changed) = app.styles.edit(sid, name, steps)?;
    if changed {
        start_compile(app, sid)?;
    }
    Ok(changed)
}

/// Delete style `sid` with its files.
pub fn delete_style(app: &App, sid: &str) -> Result<()> {
    let _guard = app.styles.lock(sid)?;
    std::fs::remove_dir_all(app.root.style_dir(sid)?)?;
    app.styles.bump();
    Ok(())
}

/// Save generative-style settings; the strength is rounded to 0.01 to two decimals.
pub fn set_style_settings(app: &App, sid: &str, mut settings: Settings) -> Result<StyleMeta> {
    settings.harmonize_strength = (settings.harmonize_strength * 100.0).round_ties_even() / 100.0;
    app.styles.set_settings(sid, settings)
}

/// File name for an exported `.cube`.
pub fn lut_filename(style: &StyleMeta) -> String {
    let name = style
        .name
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_".contains(*c))
        .collect::<String>();
    format!(
        "{}.cube",
        if name.trim().is_empty() {
            style.id.as_str()
        } else {
            name.trim()
        }
    )
}
