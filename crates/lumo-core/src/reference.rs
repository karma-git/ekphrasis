//! A referenced v0 is a logical version, never a link into a writable library.
//! Keep originals out of process workspaces and apply the same orientation and
//! colour conversion as managed import on every full-resolution read.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use image::DynamicImage;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::{
    locks::PhotoLocks,
    meta::PhotoMeta,
    store::Root,
    upload::{decode_for_import, MAX_PIXELS},
    Error, Result,
};

pub const REFERENCE_FILE: &str = "v0.ref.png";

#[derive(Debug, Serialize, Deserialize)]
pub struct Reference {
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
}

impl Reference {
    pub(crate) fn read(root: &Root, path: &Path) -> Result<(Self, Vec<u8>)> {
        let path = path.canonicalize()?;
        let library = root.base().canonicalize()?;
        if !path.is_file()
            || ["data", "styles", "models", "batches", "instagram"]
                .iter()
                .any(|dir| path.starts_with(library.join(dir)))
        {
            return Err(Error::BadInput(
                "Choose an original outside managed library folders".into(),
            ));
        }
        let bytes = fs::read(&path)?;
        let reference = Self {
            path,
            bytes: bytes.len() as u64,
            sha256: digest(&bytes),
        };
        Ok((reference, bytes))
    }

    fn from_meta(meta: &PhotoMeta) -> Result<Self> {
        let value = meta
            .extra
            .get("reference")
            .ok_or_else(|| Error::BadInput("Photo is not referenced".into()))?;
        Ok(serde_json::from_value(value.clone())?)
    }

    fn verified_bytes(&self, pid: &str) -> Result<Vec<u8>> {
        let hint = format!("Use photos relink {pid} <path> with the original file.");
        let unavailable = || Error::NotFound(format!("Referenced original unavailable. {hint}"));
        let metadata = self.path.symlink_metadata().map_err(|_| unavailable())?;
        if !metadata.is_file() {
            return Err(unavailable());
        }
        let changed = || Error::BadInput(format!("Referenced original changed. {hint}"));
        if metadata.len() != self.bytes {
            return Err(changed());
        }
        let bytes = fs::read(&self.path).map_err(|_| unavailable())?;
        if digest(&bytes) != self.sha256 {
            return Err(changed());
        }
        Ok(bytes)
    }
}

fn digest(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut hash = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(hash, "{byte:02x}").unwrap();
    }
    hash
}

/// Path-only consumers (including external editors) may write to their inputs.
/// For a reference, keep a disposable, metadata-free working PNG alive until
/// the consumer exits, then remove it even on cancellation or error.
pub enum VersionInput {
    Managed(PathBuf),
    Working(NamedTempFile),
}

impl VersionInput {
    pub fn path(&self) -> &Path {
        match self {
            Self::Managed(path) => path,
            Self::Working(file) => file.path(),
        }
    }

    pub fn file(&self) -> &str {
        self.path()
            .file_name()
            .and_then(|s| s.to_str())
            .expect("version file name")
    }
}

impl Root {
    pub fn relink(&self, locks: &Arc<PhotoLocks>, pid: &str, path: &Path) -> Result<PhotoMeta> {
        let _guard = locks.try_lock(self, pid)?;
        let mut meta = self.load_meta(pid)?;
        let before = Reference::from_meta(&meta)?;
        let (after, _) = Reference::read(self, path)?;
        if after.bytes != before.bytes || after.sha256 != before.sha256 {
            return Err(Error::BadInput(
                "Relink requires the same original (size and SHA-256 must match)".into(),
            ));
        }
        meta.extra
            .insert("reference".into(), serde_json::to_value(after)?);
        self.save_meta(&meta)?;
        Ok(meta)
    }

    /// For cache identity and Reveal in Finder only. Use version_image for pixels.
    pub fn version_path(&self, pid: &str, file: &str) -> Result<PathBuf> {
        if file == REFERENCE_FILE {
            Ok(Reference::from_meta(&self.load_meta(pid)?)?.path)
        } else if Path::new(file).file_name().is_some_and(|s| s == file) {
            Ok(self.photo_dir(pid)?.join(file))
        } else {
            Err(Error::BadInput("Invalid version filename".into()))
        }
    }

    pub fn version_image(&self, pid: &str, file: &str) -> Result<DynamicImage> {
        if file == REFERENCE_FILE {
            let bytes = Reference::from_meta(&self.load_meta(pid)?)?.verified_bytes(pid)?;
            return decode_for_import(&bytes, MAX_PIXELS)
                .map(|original| original.image)
                .ok_or_else(|| Error::Image("Cannot decode referenced original".into()));
        }
        image::open(self.version_path(pid, file)?).map_err(|e| Error::Image(e.to_string()))
    }

    pub fn version_input(&self, pid: &str, file: &str) -> Result<VersionInput> {
        if file != REFERENCE_FILE {
            return Ok(VersionInput::Managed(self.version_path(pid, file)?));
        }
        let image = self.version_image(pid, file)?;
        let mut tmp = tempfile::Builder::new()
            .prefix("working-")
            .suffix(".png")
            .tempfile_in(self.photo_dir(pid)?)?;
        image
            .write_to(tmp.as_file_mut(), image::ImageFormat::Png)
            .map_err(|e| Error::Image(e.to_string()))?;
        Ok(VersionInput::Working(tmp))
    }

    /// Explicit overwrites must not clobber any referenced original, even
    /// through a path alias or from an export of a different photo.
    pub fn write_export(&self, target: &Path, bytes: &[u8], overwrite: bool) -> Result<()> {
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()?;
        let target = parent.join(
            target
                .file_name()
                .ok_or_else(|| Error::BadInput("Missing output filename".into()))?,
        );
        if target.is_symlink() {
            return Err(Error::BadInput("Symlink output refused".into()));
        }
        let exists = target.try_exists()?;
        for photo in self.list_photos()? {
            if photo.extra.contains_key("reference") {
                let source = Reference::from_meta(&photo)?.path;
                if source == target
                    || (exists
                        && source.try_exists()?
                        && same_file::is_same_file(&source, &target)?)
                {
                    return Err(Error::BadInput(
                        "Cannot overwrite a referenced original".into(),
                    ));
                }
            }
        }
        // Never follow a final symlink or truncate another hard link in place.
        let mut tmp = NamedTempFile::new_in(&parent)?;
        tmp.write_all(bytes)?;
        if overwrite {
            tmp.persist(&target)
        } else {
            tmp.persist_noclobber(&target)
        }
        .map_err(|e| e.error)?;
        Ok(())
    }
}
