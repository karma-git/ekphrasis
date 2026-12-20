//! Per-user desktop settings and cache paths.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::presets::Preset;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folder with `data/`, `styles/`, `models/`; asked on first run.
    pub root: Option<PathBuf>,
    pub providers: Option<ekphrasis::providers::Config>,
    pub default_preset: Preset,
}

/// Location of settings and the single-instance socket.
pub fn support_dir() -> PathBuf {
    if let Some(profile) = profile_dir() {
        return profile.join("support");
    }
    #[cfg(target_os = "macos")]
    {
        home().join("Library/Application Support/Ekphrasis")
    }
    #[cfg(target_os = "linux")]
    {
        xdg().config_dir().to_owned()
    }
}

/// Generated previews.
pub fn cache_dir() -> PathBuf {
    if let Some(profile) = profile_dir() {
        return profile.join("cache");
    }
    #[cfg(target_os = "macos")]
    {
        home().join("Library/Caches/Ekphrasis")
    }
    #[cfg(target_os = "linux")]
    {
        xdg().cache_dir().to_owned()
    }
}

/// An optional isolated profile for testing the packaged app without personal settings.
pub fn profile_dir() -> Option<PathBuf> {
    std::env::var_os("EKPHRASIS_GUI_PROFILE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

#[cfg(target_os = "linux")]
pub fn xdg() -> directories::ProjectDirs {
    directories::ProjectDirs::from_path("ekphrasis".into())
        .expect("a home directory is required to store desktop settings")
}

#[cfg(target_os = "macos")]
pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The app was called "Photo Codex": move its settings, cache and logs under the new name
/// once, so the chosen folder is remembered. Skipped for test profiles.
#[cfg(target_os = "macos")]
pub fn migrate_legacy_dirs() {
    if profile_dir().is_none() {
        migrate_legacy_in(&home());
    }
}

#[cfg(target_os = "macos")]
fn migrate_legacy_in(home: &Path) {
    for parent in [
        "Library/Application Support",
        "Library/Caches",
        "Library/Logs",
    ] {
        let (old, new) = (
            home.join(parent).join("Photo Codex"),
            home.join(parent).join("Ekphrasis"),
        );
        if old.is_dir() && !new.exists() {
            if let Err(e) = std::fs::rename(&old, &new) {
                eprintln!("move {} → {}: {e}", old.display(), new.display());
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_round_trip() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(t.path()), Settings::default());
        let s = Settings {
            root: Some("/tmp/фото".into()),
            providers: Some(ekphrasis::providers::Config::default()),
            default_preset: Preset::Ghibli,
        };
        s.save(t.path()).unwrap();
        assert_eq!(Settings::load(t.path()), s);
    }

    #[test]
    fn broken_file_gives_defaults() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(Settings::path(t.path()), b"{not json").unwrap();
        assert_eq!(Settings::load(t.path()), Settings::default());
        // Settings from older versions with server fields still load.
        std::fs::write(
            Settings::path(t.path()),
            br#"{"root":"/x","port":9001,"autostart_server":true}"#,
        )
        .unwrap();
        let legacy = Settings::load(t.path());
        assert_eq!(legacy.root, Some("/x".into()));
        assert_eq!(legacy.default_preset, Preset::GtaVi);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn legacy_dirs_move_once() {
        let t = tempfile::tempdir().unwrap();
        let support = t.path().join("Library/Application Support");
        std::fs::create_dir_all(support.join("Photo Codex")).unwrap();
        std::fs::write(support.join("Photo Codex/settings.json"), "{}").unwrap();
        std::fs::create_dir_all(t.path().join("Library/Caches/Photo Codex")).unwrap();
        std::fs::create_dir_all(t.path().join("Library/Caches/Ekphrasis")).unwrap();
        migrate_legacy_in(t.path());
        assert!(support.join("Ekphrasis/settings.json").is_file());
        assert!(!support.join("Photo Codex").exists());
        // An existing new folder wins; the old one is left alone.
        assert!(t.path().join("Library/Caches/Photo Codex").is_dir());
    }
}
