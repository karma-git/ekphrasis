//! Downscaled copies (≤ 1600 px) for live preview, "Авто" and smart crop; a small LRU cache.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use image::DynamicImage;
use lumo_core::{Error, Result};

use crate::geometry::{fit_long_side, normalize};

pub const PREVIEW_SIDE: u32 = 1600;
const CACHE_SIZE: usize = 8;

type Key = (PathBuf, Option<SystemTime>);

fn cache() -> &'static Mutex<VecDeque<(Key, DynamicImage)>> {
    static CACHE: OnceLock<Mutex<VecDeque<(Key, DynamicImage)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VecDeque::new()))
}

pub fn open_image(path: &Path) -> Result<DynamicImage> {
    image::open(path)
        .map(normalize)
        .map_err(|e| Error::Image(format!("{}: {e}", path.display())))
}

/// The version file downscaled to fit 1600 px; cached by path and modification time.
pub fn preview_base(path: &Path) -> Result<DynamicImage> {
    let mtime = std::fs::metadata(path)?.modified().ok();
    let key = (path.to_path_buf(), mtime);
    {
        let mut c = cache().lock().unwrap();
        if let Some(pos) = c.iter().position(|(k, _)| *k == key) {
            let item = c.remove(pos).expect("present");
            let im = item.1.clone();
            c.push_back(item);
            return Ok(im);
        }
    }
    let im = fit_long_side(open_image(path)?, PREVIEW_SIDE);
    let mut c = cache().lock().unwrap();
    c.push_back((key, im.clone()));
    while c.len() > CACHE_SIZE {
        c.pop_front();
    }
    Ok(im)
}
