//! Thumbnails and screen previews (requirements R4.5, N2, N3, design §5.3).
//!
//! Decoding always happens on worker threads; the UI only receives ready RGBA handles.
//! Thumbnails are also kept on disk outside `data/`, so the data format does not change.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use iced::widget::image::Handle;
use image::DynamicImage;
use lru::LruCache;
use lumo_core::store::Root;
use lumo_core::{Error, Result};

pub const THUMB_SIDE: u32 = 320;
const THUMB_QUALITY: u8 = 85;
/// Thumbnails in memory: 320 px RGBA ≈ 0.3 MB each.
const THUMBS_IN_MEMORY: usize = 2000;
const PREVIEWS_IN_MEMORY: usize = 8;
/// Longest side of an on-screen picture.
pub const MAX_PICTURE_SIDE: u32 = 4096;

/// A decoded picture ready for the GPU, with its size in pixels.
#[derive(Clone)]
pub struct Picture {
    pub handle: Handle,
    pub width: u32,
    pub height: u32,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({}×{})", self.width, self.height)
    }
}

pub fn rgba_handle(im: &DynamicImage) -> Handle {
    let rgba = im.to_rgba8();
    Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
}

pub struct Cache {
    dir: PathBuf,
    thumbs: Mutex<LruCache<String, (u64, Handle)>>,
    pictures: Mutex<LruCache<(PathBuf, u32, u64), Picture>>,
    full: Mutex<Option<(PathBuf, u64, Picture)>>,
    workers: Arc<tokio::sync::Semaphore>,
}

fn mtime(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos().try_into().unwrap_or(u64::MAX))
}

fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1))
}

fn image_error(e: impl std::fmt::Display) -> Error {
    Error::Image(e.to_string())
}

impl Cache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            thumbs: Mutex::new(LruCache::new(NonZeroUsize::new(THUMBS_IN_MEMORY).unwrap())),
            pictures: Mutex::new(LruCache::new(
                NonZeroUsize::new(PREVIEWS_IN_MEMORY).unwrap(),
            )),
            full: Mutex::new(None),
            workers: Arc::new(tokio::sync::Semaphore::new(worker_count())),
        }
    }

    #[cfg(test)]
    pub fn with_limits(dir: PathBuf, thumbs: usize, pictures: usize) -> Self {
        Self {
            dir,
            thumbs: Mutex::new(LruCache::new(NonZeroUsize::new(thumbs).unwrap())),
            pictures: Mutex::new(LruCache::new(NonZeroUsize::new(pictures).unwrap())),
            full: Mutex::new(None),
            workers: Arc::new(tokio::sync::Semaphore::new(worker_count())),
        }
    }

    fn key(pid: &str, file: &str) -> String {
        format!("{pid}/{file}")
    }

    /// Disk location of a thumbnail; a new `mtime` gives a new file.
    pub fn thumb_path(&self, pid: &str, file: &str, mtime: u64) -> PathBuf {
        self.dir
            .join("thumbs")
            .join(pid)
            .join(format!("{file}-{mtime}.jpg"))
    }

    /// Memory only; never blocks on disk.
    pub fn cached_thumb(&self, pid: &str, file: &str) -> Option<Handle> {
        self.thumbs
            .lock()
            .unwrap()
            .get(&Self::key(pid, file))
            .map(|(_, h)| h.clone())
    }

    /// Only visible thumbnails are queued, bounded to leave one CPU for the UI.
    pub async fn load_thumb(
        self: Arc<Self>,
        root: Root,
        pid: String,
        file: String,
    ) -> crate::ctx::Res<Handle> {
        let _permit = self
            .workers
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| e.to_string())?;
        crate::ctx::blocking(move || self.thumb(&root, &pid, &file)).await
    }

    /// Blocking: memory → disk cache → decode the version and write the disk cache.
    pub fn thumb(&self, root: &Root, pid: &str, file: &str) -> Result<Handle> {
        let source = root.version_path(pid, file)?;
        let stamp = mtime(&source);
        let key = Self::key(pid, file);
        if let Some((m, h)) = self.thumbs.lock().unwrap().get(&key) {
            if *m == stamp {
                return Ok(h.clone());
            }
        }
        let path = self.thumb_path(pid, file, stamp);
        let small = match image::open(&path) {
            Ok(im) => im,
            Err(_) => {
                let small = root
                    .version_image(pid, file)?
                    .thumbnail(THUMB_SIDE, THUMB_SIDE);
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                lumo_core::upload::save_jpeg(&small, &path, THUMB_QUALITY)?;
                small
            }
        };
        let handle = rgba_handle(&small);
        self.thumbs
            .lock()
            .unwrap()
            .put(key, (stamp, handle.clone()));
        Ok(handle)
    }

    /// Resolve a virtual version before decoding. The source may have an
    /// embedded profile, EXIF rotation or an extension unsupported by image::open.
    pub fn version_picture(
        &self,
        root: &Root,
        pid: &str,
        file: &str,
        side: Option<u32>,
    ) -> Result<Picture> {
        if file != lumo_core::reference::REFERENCE_FILE {
            let path = root.version_path(pid, file)?;
            return match side {
                Some(limit) => self.picture(&path, limit),
                None => self.full_picture(&path),
            };
        }
        let mut image = root.version_image(pid, file)?;
        if let Some(limit) = side {
            let limit = limit.clamp(1, MAX_PICTURE_SIDE);
            if image.width().max(image.height()) > limit {
                image = image.thumbnail(limit, limit);
            }
        }
        Ok(Picture {
            handle: rgba_handle(&image),
            width: image.width(),
            height: image.height(),
        })
    }

    /// One full-resolution image is retained for zooming beyond the fitted preview.
    pub fn full_picture(&self, path: &Path) -> Result<Picture> {
        let stamp = mtime(path);
        if let Some((cached, modified, picture)) = &*self.full.lock().unwrap() {
            if cached == path && *modified == stamp {
                return Ok(picture.clone());
            }
        }
        let im = image::open(path).map_err(image_error)?;
        let picture = Picture {
            handle: rgba_handle(&im),
            width: im.width(),
            height: im.height(),
        };
        *self.full.lock().unwrap() = Some((path.to_path_buf(), stamp, picture.clone()));
        Ok(picture)
    }

    /// Blocking: the picture at `path`, scaled so the long side is at most `max_side`.
    pub fn picture(&self, path: &Path, max_side: u32) -> Result<Picture> {
        let max_side = max_side.clamp(1, MAX_PICTURE_SIDE);
        let key = (path.to_path_buf(), max_side, mtime(path));
        if let Some(p) = self.pictures.lock().unwrap().get(&key) {
            return Ok(p.clone());
        }
        let im = if let Some(rgba) = crate::native_preview::jpeg(path, max_side) {
            DynamicImage::ImageRgba8(rgba)
        } else {
            let im = image::open(path).map_err(image_error)?;
            if im.width().max(im.height()) > max_side {
                im.thumbnail(max_side, max_side)
            } else {
                im
            }
        };
        let (width, height) = (im.width(), im.height());
        let picture = Picture {
            handle: Handle::from_rgba(width, height, im.into_rgba8().into_raw()),
            width,
            height,
        };
        self.pictures.lock().unwrap().put(key, picture.clone());
        Ok(picture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::PID;
    use lumo_core::testing::fixture_root;

    fn first_file(root: &Root) -> String {
        root.load_meta(PID).unwrap().versions[0].file.clone()
    }

    #[test]
    fn thumbs_are_small_cached_on_disk_and_follow_mtime() {
        let t = fixture_root();
        let root = Root::new(t.path());
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        let file = first_file(&root);
        let h = cache.thumb(&root, PID, &file).unwrap();
        assert!(cache.cached_thumb(PID, &file).is_some());
        let src = root.photo_dir(PID).unwrap().join(&file);
        let path = cache.thumb_path(PID, &file, mtime(&src));
        assert!(path.is_file());
        let (w, h2) = image::image_dimensions(&path).unwrap();
        assert!(w.max(h2) <= THUMB_SIDE);
        assert_eq!(cache.thumb(&root, PID, &file).unwrap(), h, "memory hit");

        // A fresh cache reads the disk file instead of the source.
        let fresh = Cache::new(dir.path().to_path_buf());
        std::fs::write(&path, b"broken").unwrap();
        assert!(
            fresh.thumb(&root, PID, &file).is_ok(),
            "broken cache file is rebuilt"
        );

        // Another mtime → another file.
        assert_ne!(
            cache.thumb_path(PID, &file, 1),
            cache.thumb_path(PID, &file, 2)
        );
    }

    #[test]
    fn lru_drops_the_oldest() {
        let t = fixture_root();
        let root = Root::new(t.path());
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::with_limits(dir.path().to_path_buf(), 1, 1);
        let meta = root.load_meta(PID).unwrap();
        let (a, b) = (&meta.versions[0].file, &meta.versions[1].file);
        cache.thumb(&root, PID, a).unwrap();
        cache.thumb(&root, PID, b).unwrap();
        assert!(cache.cached_thumb(PID, a).is_none());
        assert!(cache.cached_thumb(PID, b).is_some());
    }

    #[test]
    fn full_picture_keeps_source_size_and_invalidates_on_change() {
        let t = fixture_root();
        let cache = Cache::new(t.path().join("cache"));
        let path = t.path().join("source.png");
        image::RgbImage::new(10, 20).save(&path).unwrap();
        let first = cache.full_picture(&path).unwrap();
        assert_eq!((first.width, first.height), (10, 20));
        assert_eq!(first.handle, cache.full_picture(&path).unwrap().handle);
        image::RgbImage::new(30, 40).save(&path).unwrap();
        std::fs::File::open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(42)),
            )
            .unwrap();
        let next = cache.full_picture(&path).unwrap();
        assert_eq!((next.width, next.height), (30, 40));
        assert_ne!(first.handle, next.handle);
    }

    #[test]
    fn disk_cache_avoids_decoding_the_source() {
        let t = fixture_root();
        let root = Root::new(t.path());
        let dir = t.path().join("cache");
        let cache = Cache::new(dir.clone());
        let file = first_file(&root);
        cache.thumb(&root, PID, &file).unwrap();
        let source = root.photo_dir(PID).unwrap().join(&file);
        let modified = std::fs::metadata(&source).unwrap().modified().unwrap();
        std::fs::write(&source, b"undecodable source").unwrap();
        std::fs::File::open(&source)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert!(Cache::new(dir).thumb(&root, PID, &file).is_ok());
    }

    #[test]
    fn picture_is_limited() {
        let t = fixture_root();
        let root = Root::new(t.path());
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().to_path_buf());
        let path = root.photo_dir(PID).unwrap().join(first_file(&root));
        let p = cache.picture(&path, 4).unwrap();
        assert!(p.width.max(p.height) <= 4);
    }

    #[test]
    #[ignore = "release performance: 24 MP JPEG preview under 300 ms"]
    fn twenty_four_mp_preview_under_three_hundred_ms() {
        let root = lumo_core::testing::test_root();
        let path = root.path().join("24mp.jpg");
        let image = image::RgbImage::from_fn(6000, 4000, |x, y| {
            image::Rgb([(x / 8) as u8, (y / 8) as u8, ((x + y) / 16) as u8])
        });
        lumo_core::upload::save_jpeg(&DynamicImage::ImageRgb8(image), &path, 90).unwrap();
        let cache = Cache::new(root.path().join("cache"));
        let start = std::time::Instant::now();
        let picture = cache
            .picture(&path, crate::screens::photo::PICTURE_SIDE)
            .unwrap();
        let elapsed = start.elapsed();
        eprintln!("JPEG 24 MP preview: {elapsed:?}");
        assert!(picture.width.max(picture.height) <= crate::screens::photo::PICTURE_SIDE);
        assert!(
            elapsed < std::time::Duration::from_millis(300),
            "{elapsed:?}"
        );
    }
}
