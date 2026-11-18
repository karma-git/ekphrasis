//! Test isolation shared by every crate (design §11).
//!
//! Tests never touch the real `data/` or `styles/`: each one gets a fresh project root
//! inside `KIROCREW_SCRATCH`, and refuses to run when that variable is missing.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

pub const SCRATCH_VAR: &str = "KIROCREW_SCRATCH";
pub const MISSING_SCRATCH: &str = "KIROCREW_SCRATCH is required; refusing to use real data";

/// Resolve the scratch directory from the variable's value.
pub fn scratch_dir(value: Option<OsString>) -> Result<PathBuf, &'static str> {
    match value {
        Some(v) if !v.is_empty() => Ok(PathBuf::from(v)),
        _ => Err(MISSING_SCRATCH),
    }
}

/// A temporary project root with `data/` and `styles/`, deleted on drop.
pub struct TestRoot {
    dir: TempDir,
}

impl TestRoot {
    pub fn path(&self) -> &Path {
        self.dir.path()
    }
}

/// Create an isolated project root inside `KIROCREW_SCRATCH`; panics without it.
pub fn test_root() -> TestRoot {
    let scratch = scratch_dir(std::env::var_os(SCRATCH_VAR)).unwrap_or_else(|msg| panic!("{msg}"));
    std::fs::create_dir_all(&scratch).expect("create scratch dir");
    let dir = tempfile::Builder::new()
        .prefix("pc-test-")
        .tempdir_in(&scratch)
        .expect("create test root");
    for sub in ["data", "styles"] {
        std::fs::create_dir(dir.path().join(sub)).expect("create test subdir");
    }
    TestRoot { dir }
}

/// Photos in `rust/tests/fixtures/root`, in the original Python-era format (frozen fixtures):
/// branches v0→v1→v3 and v0→v2; a manual edit with `ops`; a generative style result with QA attempts.
pub const FIXTURE_PHOTOS: [&str; 3] = ["a1b2c3d4e5f6", "0f1e2d3c4b5a", "9a8b7c6d5e4f"];
pub const FIXTURE_STYLE: &str = "5c4b3a2f1e0d";

pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

/// A test root pre-filled with a copy of the Python-written fixture project.
pub fn fixture_root() -> TestRoot {
    let root = test_root();
    copy_dir(&fixtures_dir().join("root"), root.path()).expect("copy fixtures");
    root
}

pub fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_scratch_is_refused() {
        assert_eq!(scratch_dir(None), Err(MISSING_SCRATCH));
        assert_eq!(scratch_dir(Some(OsString::new())), Err(MISSING_SCRATCH));
    }

    #[test]
    fn root_lives_inside_scratch() {
        let root = test_root();
        let scratch = std::fs::canonicalize(std::env::var_os(SCRATCH_VAR).unwrap()).unwrap();
        let path = std::fs::canonicalize(root.path()).unwrap();
        assert!(path.starts_with(&scratch));
        assert!(path.join("data").is_dir());
        assert!(path.join("styles").is_dir());
    }
}
