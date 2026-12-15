//! Manual editing shared by CLI, web routes and MCP.

use std::io::Write;
use std::time::Instant;

use ek_core::locks::PhotoLocks;
use ek_core::meta::PhotoMeta;
use ek_core::store::{current_version, next_version_n, version, NewVersion, Root};
use ek_core::{Error, Result};

use crate::adjust::render;
use crate::ops::Ops;
use crate::recipe::{Recipe, RECIPE_VERSION};
use serde_json::{json, Value};

pub fn open_version(
    root: &Root,
    pid: &str,
    base: Option<u32>,
) -> Result<(PhotoMeta, ek_core::meta::Version, image::DynamicImage)> {
    let meta = root.load_meta(pid)?;
    let v = match base {
        Some(n) => version(&meta, n)?,
        None => current_version(&meta)?,
    }
    .clone();
    let image =
        image::open(root.photo_dir(pid)?.join(&v.file)).map_err(|e| Error::Image(e.to_string()))?;
    Ok((meta, v, image))
}

pub fn apply(
    root: &Root,
    locks: &std::sync::Arc<PhotoLocks>,
    pid: &str,
    base: Option<u32>,
    ops: &Ops,
) -> Result<PhotoMeta> {
    apply_generated(root, locks, pid, base, |_| ops.clone()).map(|(meta, _)| meta)
}

pub fn apply_generated(
    root: &Root,
    locks: &std::sync::Arc<PhotoLocks>,
    pid: &str,
    base: Option<u32>,
    generate: impl FnOnce(&image::DynamicImage) -> Ops,
) -> Result<(PhotoMeta, Ops)> {
    let _guard = locks.try_lock(root, pid)?;
    let started = Instant::now();
    let (meta, source, image) = open_version(root, pid, base)?;
    let ops = generate(&image);
    if ops.is_noop() {
        return Ok((meta, ops));
    }
    let result = render(&image, &ops);
    let version = NewVersion {
        n: next_version_n(&meta),
        parent: source.n,
        prompt: ops.describe((result.width(), result.height())),
        ..NewVersion::default()
    }
    .with("mode", "tools")
    .with("ops", ops.to_json());
    save_render(root, pid, started, &result, version).map(|meta| (meta, ops))
}

/// Render a self-contained recipe locally, preserving the selected parent and operation stack.
pub fn apply_recipe(
    root: &Root,
    locks: &std::sync::Arc<PhotoLocks>,
    pid: &str,
    base: Option<u32>,
    recipe: &Value,
) -> Result<PhotoMeta> {
    let _guard = locks.try_lock(root, pid)?;
    let started = Instant::now();
    let parsed = inline_recipe(recipe)?;
    let (meta, source, image) = open_version(root, pid, base)?;
    let result = parsed.apply(&image);
    let version = NewVersion {
        n: next_version_n(&meta),
        parent: source.n,
        prompt: format!("Рецепт: {}", recipe["ops"]),
        ..NewVersion::default()
    }
    .with("mode", "recipe")
    .with(
        "recipe",
        json!({"version": RECIPE_VERSION, "ops": recipe["ops"]}),
    );
    save_render(root, pid, started, &result, version)
}

fn save_render(
    root: &Root,
    pid: &str,
    started: Instant,
    result: &image::DynamicImage,
    mut version: NewVersion,
) -> Result<PhotoMeta> {
    version.file = format!("v{}.png", version.n);
    let path = root.photo_dir(pid)?.join(&version.file);
    // Never overwrite an existing result, even with stale metadata.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let saved = (|| {
        let mut writer = std::io::BufWriter::new(file);
        result
            .write_to(&mut writer, image::ImageFormat::Png)
            .map_err(|e| Error::Image(e.to_string()))?;
        writer.flush()?;
        version.seconds = started.elapsed().as_secs_f64().round_ties_even() as u64;
        version.reply = "Готово локально, без Codex".into();
        root.add_version(pid, version)
    })();
    if saved.is_err() {
        let _ = std::fs::remove_file(path);
    }
    saved
}

/// A pasted recipe has no style directory from which to resolve external LUTs.
pub fn inline_recipe(recipe: &Value) -> Result<Recipe> {
    if recipe
        .get("ops")
        .and_then(Value::as_array)
        .is_some_and(|ops| ops.iter().any(|op| op["op"] == "lut"))
    {
        return Err(Error::BadInput("LUT files require a saved style".into()));
    }
    Recipe::from_value(recipe, std::path::Path::new(""))
}
