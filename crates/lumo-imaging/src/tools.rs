//! Manual editing shared by CLI, web routes and MCP.

use std::io::Write;
use std::time::Instant;

use lumo_core::locks::PhotoLocks;
use lumo_core::meta::PhotoMeta;
use lumo_core::store::{current_version, next_version_n, version, NewVersion, Root};
use lumo_core::{Error, Result};

use crate::ops::Ops;
use crate::recipe::{MaskResolver, Recipe};
use serde_json::Value;

pub fn open_version(
    root: &Root,
    pid: &str,
    base: Option<u32>,
) -> Result<(PhotoMeta, lumo_core::meta::Version, image::DynamicImage)> {
    let meta = root.load_meta(pid)?;
    let v = match base {
        Some(n) => version(&meta, n)?,
        None => current_version(&meta)?,
    }
    .clone();
    let image = root.version_image(pid, &v.file)?;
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

/// Store the editable overlay with its rendered version. A subsequent edit can
/// start again at the clean parent instead of drawing over baked-in lettering.
pub fn apply_hud(
    root: &Root,
    locks: &std::sync::Arc<PhotoLocks>,
    pid: &str,
    base: u32,
    hud: &crate::hud::Hud,
) -> Result<PhotoMeta> {
    let _guard = locks.try_lock(root, pid)?;
    let started = Instant::now();
    let (meta, source, image) = open_version(root, pid, Some(base))?;
    let rendered = hud.apply_in(Some(root), image)?;
    let mut prompt = String::from("PS5");
    for sticker in &hud.stickers {
        prompt.push_str(" · ");
        prompt.push_str(&sticker.asset.name);
    }
    if hud.layout.visible(crate::hud::Layer::Menu) {
        for row in &hud.rows {
            if !row.label.trim().is_empty() {
                prompt.push_str(" · ");
                prompt.push_str(row.label.trim());
            }
        }
    }
    if hud.layout.visible(crate::hud::Layer::Switch) {
        prompt.push_str(" · R1 · Jason / Lucia");
    }
    let version = NewVersion {
        n: next_version_n(&meta),
        parent: source.n,
        prompt,
        ..NewVersion::default()
    }
    .with("mode", "ps5")
    .with("ps5_overlay", serde_json::to_value(hud)?);
    save_render(root, pid, started, &rendered, version)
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
    let recipe = inline_recipe(&ops.recipe())?;
    let result = recipe.apply(&image)?;
    let version = NewVersion {
        n: next_version_n(&meta),
        parent: source.n,
        prompt: ops.describe((result.width(), result.height())),
        ..NewVersion::default()
    }
    .with("mode", "tools")
    .with("ops", ops.to_json())
    .with("recipe", recipe.snapshot());
    save_render(root, pid, started, &result, version).map(|meta| (meta, ops))
}

/// A new stack branches from a selected frame. Re-rendering a saved stack
/// branches from its *parent*, keeping both the previous output and the base.
pub enum RecipeEdit<'a> {
    New {
        base: Option<u32>,
        recipe: &'a Value,
    },
    Replay {
        version: u32,
        replacement: Option<&'a Value>,
    },
}

/// Recover the same declarative inputs from new and legacy tool versions.
pub fn saved_recipe(v: &lumo_core::meta::Version) -> Option<Value> {
    if let Some(recipe) = v.extra.get("recipe") {
        return Some(recipe.clone());
    }
    let ops = crate::ops::parse_ops(v.extra.get("ops")?).ok()?;
    (!ops.is_noop()).then(|| ops.recipe())
}

pub fn apply_recipe(
    root: &Root,
    locks: &std::sync::Arc<PhotoLocks>,
    pid: &str,
    edit: RecipeEdit<'_>,
    resolve_mask: &MaskResolver<'_>,
) -> Result<PhotoMeta> {
    let _guard = locks.try_lock(root, pid)?;
    let started = Instant::now();
    let mut style = None;
    let (base, parsed) = match edit {
        RecipeEdit::New { base, recipe } => (base, inline_recipe(recipe)?),
        RecipeEdit::Replay {
            version: n,
            replacement,
        } => {
            let history = root.load_meta(pid)?;
            let previous = version(&history, n)?;
            let base = previous
                .parent
                .ok_or_else(|| Error::BadInput("original has no recipe".into()))?;
            let saved = saved_recipe(previous)
                .ok_or_else(|| Error::BadInput("version has no recipe".into()))?;
            let recipe = replacement.unwrap_or(&saved);
            let uses_lut = |spec: &Value| {
                spec["ops"]
                    .as_array()
                    .is_some_and(|ops| ops.iter().any(|op| op["op"] == "lut"))
            };
            let parsed = if uses_lut(&saved) && uses_lut(recipe) {
                // A saved LUT op still depends on the corresponding style or one-off cube.
                let dir = match previous.extra.get("style").and_then(Value::as_str) {
                    Some(sid) => {
                        style = Some(sid.to_owned());
                        root.style_dir(sid)?
                    }
                    None => root.photo_dir(pid)?,
                };
                Recipe::from_value(recipe, &dir)?
            } else {
                inline_recipe(recipe)?
            };
            (Some(base), parsed)
        }
    };
    let (meta, source, image) = open_version(root, pid, base)?;
    let result = parsed.apply_with_masks(&image, resolve_mask)?;
    let snapshot = parsed.snapshot();
    let mut version = NewVersion {
        n: next_version_n(&meta),
        parent: source.n,
        prompt: format!("Рецепт: {}", snapshot["ops"]),
        ..NewVersion::default()
    }
    .with("mode", "recipe")
    .with("recipe", snapshot);
    if let Some(style) = style {
        version = version.with("style", style);
    }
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
