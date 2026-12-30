//! Prepare a Lumo folder (requirements R1.3, R12.3, design §4.3).
//!
//! `presets.yaml` is embedded in the app and written only where missing.

use std::fs::File;
use std::path::Path;

use fs2::FileExt;
use lumo_core::store::Root;

use crate::presets::PRESETS;

/// Lock held while this app works on a root; a second window on the same root sees it.
pub const LOCK_FILE: &str = ".lumo-gui.lock";
const LEGACY_LOCK_FILE: &str = ".ekphrasis-gui.lock";

#[derive(Debug, PartialEq, Eq)]
pub enum Warning {
    /// Another Lumo window already works on this folder.
    OtherWindow,
}

pub struct Prepared {
    pub root: Root,
    /// Keep alive while the root is in use.
    pub lock: Option<File>,
    pub warnings: Vec<Warning>,
}

/// Create `data/` and `styles/`, write a missing `presets.yaml`, take the folder lock.
pub fn prepare(base: &Path) -> lumo_core::Result<Prepared> {
    let root = Root::new(base);
    root.ensure_dirs()?;
    let presets = base.join("presets.yaml");
    if !presets.exists() {
        std::fs::write(&presets, PRESETS)?;
    }
    // Keep using an existing library's lock so an older editor can see us.
    let legacy = root.data().join(LEGACY_LOCK_FILE);
    let path = if legacy.try_exists()? {
        legacy
    } else {
        root.data().join(LOCK_FILE)
    };
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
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
    fn existing_library_shares_the_previous_editors_lock() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let other = File::create(data.join(LEGACY_LOCK_FILE)).unwrap();
        other.try_lock_exclusive().unwrap();
        assert_eq!(prepare(t.path()).unwrap().warnings, [Warning::OtherWindow]);
        drop(other);
        assert!(prepare(t.path()).unwrap().lock.is_some());
        assert!(!data.join(LOCK_FILE).exists());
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
