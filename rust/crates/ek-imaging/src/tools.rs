//! Manual editing shared by CLI, web routes and MCP.

use std::io::Write;
use std::time::Instant;

use ek_core::locks::PhotoLocks;
use ek_core::meta::PhotoMeta;
use ek_core::store::{current_version, next_version_n, version, NewVersion, Root};
use ek_core::{Error, Result};

use crate::adjust::render;
use crate::ops::Ops;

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
    let n = next_version_n(&meta);
    let name = format!("v{n}.png");
    let path = root.photo_dir(pid)?.join(&name);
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
        root.add_version(
            pid,
            NewVersion {
                n,
                file: name,
                parent: source.n,
                prompt: ops.describe((result.width(), result.height())),
                reply: "Готово локально, без Codex".into(),
                seconds: started.elapsed().as_secs_f64().round_ties_even() as u64,
                ..NewVersion::default()
            }
            .with("mode", "tools")
            .with("ops", ops.to_json()),
        )
    })();
    if saved.is_err() {
        let _ = std::fs::remove_file(path);
    }
    saved.map(|meta| (meta, ops))
}
