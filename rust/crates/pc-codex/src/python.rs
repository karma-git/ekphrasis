//! The Python that Codex uses for Pillow edits and `style.py` (design §5).
//!
//! Photo Codex itself never needs Python; only code written by Codex does.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const PYTHON_ENV: &str = "PHOTO_CODEX_PYTHON";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Python {
    pub path: PathBuf,
    /// `import PIL, numpy` works.
    pub has_pillow: bool,
}

/// `PHOTO_CODEX_PYTHON`, then `<root>/.venv`, then `python3` on PATH.
pub fn find_python(root: &Path) -> Option<PathBuf> {
    find_python_with(std::env::var_os(PYTHON_ENV).map(PathBuf::from), root)
}

pub fn find_python_with(explicit: Option<PathBuf>, root: &Path) -> Option<PathBuf> {
    if let Some(p) = explicit.filter(|p| !p.as_os_str().is_empty()) {
        return Some(p);
    }
    let venv = if cfg!(windows) {
        root.join(".venv").join("Scripts").join("python.exe")
    } else {
        root.join(".venv").join("bin").join("python")
    };
    if venv.exists() {
        return Some(venv);
    }
    which::which("python3").ok()
}

pub fn has_pillow(python: &Path) -> bool {
    Command::new(python)
        .args(["-I", "-c", "import PIL, numpy"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Find Python and check Pillow/numpy once.
pub fn detect(root: &Path) -> Option<Python> {
    let path = find_python(root)?;
    let has_pillow = has_pillow(&path);
    Some(Python { path, has_pillow })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_python_wins_then_venv() {
        let t = pc_core::testing::test_root();
        let explicit = PathBuf::from("/opt/py/bin/python");
        assert_eq!(
            find_python_with(Some(explicit.clone()), t.path()),
            Some(explicit)
        );
        let venv = t.path().join(".venv/bin/python");
        std::fs::create_dir_all(venv.parent().unwrap()).unwrap();
        std::fs::write(&venv, "").unwrap();
        assert_eq!(find_python_with(None, t.path()), Some(venv.clone()));
        assert_eq!(find_python_with(Some(PathBuf::new()), t.path()), Some(venv));
    }

    #[test]
    fn broken_python_has_no_pillow() {
        assert!(!has_pillow(Path::new("/nonexistent/python")));
    }
}
