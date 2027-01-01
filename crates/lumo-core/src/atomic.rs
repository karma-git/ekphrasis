//! Same-directory replacement for files owned by Lumo.

use std::{fs::File, io, path::Path};

/// Publish a complete file in one rename. Concurrent writers have independent
/// staging files. Callers still need a lock for read-modify-write operations.
pub fn replace_file<E: From<io::Error>>(
    path: &Path,
    write: impl FnOnce(&mut File) -> Result<(), E>,
) -> Result<(), E> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // The gallery watcher ignores .tmp events until the final rename.
    let mut tmp = tempfile::Builder::new().suffix(".tmp").tempfile_in(dir)?;
    write(tmp.as_file_mut())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        // Keep new files private. Copy only ordinary access bits, never set-ID
        // bits or the permissions of a symlink target.
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() => {
                let mode = meta.permissions().mode() & 0o777;
                tmp.as_file()
                    .set_permissions(std::fs::Permissions::from_mode(mode))?;
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, thread};

    #[cfg(unix)]
    #[test]
    fn new_files_are_private_and_replacements_keep_access_bits() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mode = || path.metadata().unwrap().permissions().mode() & 0o777;
        replace_file(&path, |file| file.write_all(b"first")).unwrap();
        assert_eq!(mode(), 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        replace_file(&path, |file| file.write_all(b"second")).unwrap();
        assert_eq!(mode(), 0o640);
    }

    #[test]
    fn failed_write_leaves_previous_file_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.json");
        fs::write(&path, b"saved").unwrap();
        let result = replace_file(&path, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("interrupted before rename"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"saved");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn exit_before_rename_keeps_the_last_commit() {
        const CHILD: &str = "LUMO_TEST_EXIT_BEFORE_RENAME";
        if std::env::var_os(CHILD).is_some() {
            replace_file(Path::new("meta.json"), |file| -> io::Result<()> {
                file.write_all(b"partial")?;
                // Skip destructors, including NamedTempFile cleanup.
                std::process::exit(42);
            })
            .unwrap();
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.json");
        fs::write(&path, b"saved").unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "atomic::tests::exit_before_rename_keeps_the_last_commit",
            ])
            .current_dir(dir.path())
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(42));
        assert_eq!(fs::read(&path).unwrap(), b"saved");
        // A leftover staging file cannot block a subsequent save.
        replace_file(&path, |file| file.write_all(b"next")).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"next");
    }

    #[test]
    fn concurrent_writers_publish_only_complete_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.json");
        fs::write(&path, b"saved").unwrap();
        replace_file(&path, |file| {
            file.write_all(b"first ")?;
            assert_eq!(fs::read(&path)?, b"saved");
            // Force a second commit between the first writer's two writes.
            thread::scope(|scope| {
                scope
                    .spawn(|| replace_file(&path, |other| other.write_all(b"second")))
                    .join()
                    .unwrap()
            })?;
            file.write_all(b"writer")?;
            assert_eq!(fs::read(&path)?, b"second");
            Ok::<_, io::Error>(())
        })
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first writer");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
