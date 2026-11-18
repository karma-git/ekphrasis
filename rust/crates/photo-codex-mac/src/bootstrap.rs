//! Prepare a Photo Codex folder (requirements R1.3, R12.3, design §4.3).
//!
//! `presets.yaml` is embedded in the app and written only where missing.

use std::fs::File;
use std::path::Path;

use fs2::FileExt;
use pc_core::store::Root;

static PRESETS: &[u8] = include_bytes!("../../../../presets.yaml");

/// Lock held while this app works on a root; a second window on the same root sees it.
pub const LOCK_FILE: &str = ".photo-codex-gui.lock";

#[derive(Debug, PartialEq, Eq)]
pub enum Warning {
    /// Another Photo Codex window already works on this folder.
    OtherWindow,
}

pub struct Prepared {
    pub root: Root,
    /// Keep alive while the root is in use.
    pub lock: Option<File>,
    pub warnings: Vec<Warning>,
}

/// Create `data/` and `styles/`, write a missing `presets.yaml`, take the folder lock.
pub fn prepare(base: &Path) -> pc_core::Result<Prepared> {
    let root = Root::new(base);
    root.ensure_dirs()?;
    let presets = base.join("presets.yaml");
    if !presets.exists() {
        std::fs::write(&presets, PRESETS)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.data().join(LOCK_FILE))?;
    let (lock, warnings) = match file.try_lock_exclusive() {
        Ok(()) => (Some(file), vec![]),
        Err(_) => (None, vec![Warning::OtherWindow]),
    };
    Ok(Prepared {
        root,
        lock,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_folder_gets_everything() {
        let t = tempfile::tempdir().unwrap();
        let p = prepare(t.path()).unwrap();
        assert!(p.warnings.is_empty());
        assert!(t.path().join("data").join(LOCK_FILE).is_file());
        for path in ["data", "styles", "presets.yaml"] {
            assert!(t.path().join(path).exists(), "{path}");
        }
        assert!(!p.root.presets().is_empty());
    }

    #[test]
    fn existing_files_are_kept() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("presets.yaml"), "Моё: |\n  текст\n").unwrap();
        prepare(t.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(t.path().join("presets.yaml")).unwrap(),
            "Моё: |\n  текст\n"
        );
    }

    #[test]
    fn second_window_gets_warning() {
        let t = tempfile::tempdir().unwrap();
        let first = prepare(t.path()).unwrap();
        assert!(first.lock.is_some());
        let second = prepare(t.path()).unwrap();
        assert_eq!(second.warnings, [Warning::OtherWindow]);
        drop(first);
        assert!(prepare(t.path()).unwrap().warnings.is_empty());
    }
}
