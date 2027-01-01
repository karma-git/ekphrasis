//! Per-user desktop settings and cache paths.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::presets::Preset;
use crate::screens::photo::Tab;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folder with `data/`, `styles/`, `models/`; asked on first run.
    pub root: Option<PathBuf>,
    pub providers: Option<lumo::providers::Config>,
    pub default_preset: Preset,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photo_tab: Option<Tab>,
}

/// Location of settings and the single-instance socket.
pub fn support_dir() -> PathBuf {
    if let Some(profile) = profile_dir() {
        return profile.join("support");
    }
    #[cfg(target_os = "macos")]
    {
        home().join("Library/Application Support/Lumo")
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
        home().join("Library/Caches/Lumo")
    }
    #[cfg(target_os = "linux")]
    {
        xdg().cache_dir().to_owned()
    }
}

/// An optional isolated profile for testing the packaged app without personal settings.
pub fn profile_dir() -> Option<PathBuf> {
    lumo::environment::var_os("LUMO_GUI_PROFILE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

#[cfg(target_os = "linux")]
pub fn xdg() -> directories::ProjectDirs {
    directories::ProjectDirs::from_path("lumo".into())
        .expect("a home directory is required to store desktop settings")
}

#[cfg(target_os = "macos")]
pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Carry over the selected library and preferences, never a live instance
/// socket, cached previews or logs. Leave the old installation usable.
pub fn migrate_legacy_settings() {
    if profile_dir().is_some() {
        return;
    }
    #[cfg(target_os = "linux")]
    let legacy = ["ekphrasis"];
    #[cfg(target_os = "macos")]
    let legacy = ["Ekphrasis", "Photo Codex"];
    if let Err(error) = import_settings(&support_dir(), &legacy) {
        tracing::warn!("Could not import previous settings: {error}");
    }
}

fn import_settings(dir: &Path, legacy: &[&str]) -> std::io::Result<()> {
    use std::io::Write;
    let dest = Settings::path(dir);
    if dest.try_exists()? {
        return Ok(());
    }
    for name in legacy {
        let old = Settings::path(&dir.with_file_name(name));
        if !old.is_file() {
            continue;
        }
        let bytes = std::fs::read(old)?;
        // Validate first, but retain any unknown fields from earlier versions.
        serde_json::from_slice::<Settings>(&bytes)?;
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&bytes)?;
        if let Err(err) = tmp.persist_noclobber(&dest) {
            if err.error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(err.error);
            }
        }
        break;
    }
    Ok(())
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

    /// Publish settings only after the complete profile has been written.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        use std::io::Write;
        std::fs::create_dir_all(dir)?;
        let bytes = serde_json::to_vec_pretty(self)?;
        lumo_core::atomic::replace_file(&Self::path(dir), |file| file.write_all(&bytes))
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
            providers: Some(lumo::providers::Config::default()),
            default_preset: Preset::Ghibli,
            photo_tab: Some(Tab::Erase),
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
    fn migrating_a_legacy_profile_preserves_unknown_fields_and_order() {
        let t = tempfile::tempdir().unwrap();
        let old = t.path().join("ekphrasis");
        let new = t.path().join("lumo");
        let bytes = include_bytes!("../../../tests/fixtures/legacy-profile/settings.json");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(Settings::path(&old), bytes).unwrap();
        import_settings(&new, &["ekphrasis"]).unwrap();
        assert_eq!(Settings::load(&new).root, Some("Фотографии".into()));
        assert_eq!(std::fs::read(Settings::path(&new)).unwrap(), bytes);
    }

    #[test]
    fn imports_settings_once_without_moving_old_profiles_or_libraries() {
        for names in [
            &["ekphrasis"][..],
            &["Ekphrasis", "Photo Codex"],
            &["Photo Codex"],
        ] {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().join("lumo");
            let previous = t.path().join(names[0]);
            let old = Settings {
                root: Some(t.path().join("Original library")),
                default_preset: Preset::Ghibli,
                ..Settings::default()
            };
            old.save(&previous).unwrap();
            std::fs::write(previous.join("instance.sock"), []).unwrap();
            if names.len() > 1 {
                Settings::default().save(&t.path().join(names[1])).unwrap();
            }
            import_settings(&dir, names).unwrap();
            assert_eq!(Settings::load(&dir), old);
            assert_eq!(Settings::load(&previous), old);
            assert!(!dir.join("instance.sock").exists());
            assert!(!old.root.unwrap().exists());

            Settings::default().save(&dir).unwrap();
            import_settings(&dir, names).unwrap();
            assert_eq!(Settings::load(&dir), Settings::default());
        }
    }

    #[test]
    fn invalid_legacy_settings_do_not_create_a_new_profile() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("lumo");
        let old = t.path().join("ekphrasis");
        std::fs::create_dir(&old).unwrap();
        std::fs::write(Settings::path(&old), b"invalid").unwrap();
        assert!(import_settings(&dir, &["ekphrasis"]).is_err());
        assert!(!dir.exists());
    }
}
