//! `~/Library/Application Support/Photo Codex/settings.json` (requirements R1.2, R2.1).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_PORT: u16 = 8765;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folder with `data/`, `styles/`, `models/`; asked on first run.
    pub root: Option<PathBuf>,
    pub port: u16,
    pub autostart_server: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            root: None,
            port: DEFAULT_PORT,
            autostart_server: true,
        }
    }
}

/// `~/Library/Application Support/Photo Codex`.
pub fn support_dir() -> PathBuf {
    if let Some(profile) = profile_dir() {
        return profile.join("support");
    }
    home().join("Library/Application Support/Photo Codex")
}

/// `~/Library/Caches/Photo Codex`.
pub fn cache_dir() -> PathBuf {
    if let Some(profile) = profile_dir() {
        return profile.join("cache");
    }
    home().join("Library/Caches/Photo Codex")
}

/// An optional isolated profile for testing the packaged app without personal settings.
pub fn profile_dir() -> Option<PathBuf> {
    std::env::var_os("PHOTO_CODEX_GUI_PROFILE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

impl Settings {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join("settings.json")
    }

    /// Missing or broken file → defaults (a broken file is logged).
    pub fn load(dir: &Path) -> Self {
        let path = Self::path(dir);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!("settings {}: {e}; using defaults", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Write atomically: temp file, then rename.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = Self::path(dir);
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, path)
    }
}

/// Ports below 1024 need root; 0 means "any" and is not a setting.
pub fn valid_port(port: u16) -> bool {
    port >= 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_round_trip() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(t.path()), Settings::default());
        let s = Settings {
            root: Some("/tmp/фото".into()),
            port: 9000,
            autostart_server: false,
        };
        s.save(t.path()).unwrap();
        assert_eq!(Settings::load(t.path()), s);
    }

    #[test]
    fn broken_file_gives_defaults() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(Settings::path(t.path()), b"{not json").unwrap();
        assert_eq!(Settings::load(t.path()), Settings::default());
        std::fs::write(Settings::path(t.path()), br#"{"port":9001}"#).unwrap();
        let partial = Settings::load(t.path());
        assert_eq!((partial.port, partial.autostart_server), (9001, true));
    }

    #[test]
    fn ports() {
        assert!(!valid_port(80));
        assert!(valid_port(1024));
        assert!(valid_port(65535));
    }
}
