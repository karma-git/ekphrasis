//! Prepare a Photo Codex folder (requirements R1.3, R12.3, design §4.3).
//!
//! The built-in server needs `templates/`, `static/` and `presets.yaml` in the root.
//! They are embedded in the app and written only where missing.

use std::fs::File;
use std::path::{Path, PathBuf};

use fs2::FileExt;
use include_dir::{include_dir, Dir};
use pc_core::store::Root;

static TEMPLATES: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../../templates");
static STATIC: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../../static");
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

/// Create `data/` and `styles/`, write missing resources, take the folder lock.
pub fn prepare(base: &Path) -> pc_core::Result<Prepared> {
    let root = Root::new(base);
    root.ensure_dirs()?;
    write_missing(&TEMPLATES, &root.templates())?;
    write_missing(&STATIC, &root.static_dir())?;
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

fn write_missing(dir: &Dir<'_>, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for file in dir.files() {
        let target: PathBuf = to.join(file.path().file_name().unwrap_or_default());
        if !target.exists() {
            std::fs::write(&target, file.contents())?;
        }
    }
    for sub in dir.dirs() {
        write_missing(sub, &to.join(sub.path().file_name().unwrap_or_default()))?;
    }
    Ok(())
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
        for path in [
            "data",
            "styles",
            "templates/photo.html",
            "templates/base.html",
            "static/style.css",
            "static/tools.js",
            "presets.yaml",
        ] {
            assert!(t.path().join(path).exists(), "{path}");
        }
        assert!(!p.root.presets().is_empty());
    }

    #[test]
    fn existing_files_are_kept() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("presets.yaml"), "Моё: |\n  текст\n").unwrap();
        std::fs::create_dir_all(t.path().join("static")).unwrap();
        std::fs::write(t.path().join("static/style.css"), "body{}").unwrap();
        prepare(t.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(t.path().join("presets.yaml")).unwrap(),
            "Моё: |\n  текст\n"
        );
        assert_eq!(
            std::fs::read_to_string(t.path().join("static/style.css")).unwrap(),
            "body{}"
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
