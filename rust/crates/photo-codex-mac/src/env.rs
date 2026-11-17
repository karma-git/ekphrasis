//! `PATH` for an app started from Finder (requirement R3.4, design §3.4).
//!
//! Finder gives apps a bare `PATH`, so `codex` from Homebrew or npm is not found.
//! We take the login shell's `PATH` and add the usual install folders.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Folders where `codex` usually lives.
pub fn extra_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".local/bin"),
    ]
}

/// `current` + `shell` + `extra`, without duplicates, order kept.
pub fn merge(current: &OsString, shell: Option<&OsString>, extra: &[PathBuf]) -> OsString {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !out.contains(&p) {
            out.push(p);
        }
    };
    std::env::split_paths(current).for_each(&mut push);
    if let Some(shell) = shell {
        std::env::split_paths(shell).for_each(&mut push);
    }
    extra.iter().cloned().for_each(&mut push);
    std::env::join_paths(out).unwrap_or_else(|_| current.clone())
}

/// `PATH` printed by a login zsh, or `None` after 2 s or on error.
fn login_shell_path() -> Option<OsString> {
    let mut child = std::process::Command::new("/bin/zsh")
        .args(["-l", "-c", "printf %s \"$PATH\""])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| OsString::from(text))
}

/// Fix the process `PATH`. Call once, before any thread starts.
pub fn fix_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let shell = login_shell_path();
    let merged = merge(
        &current,
        shell.as_ref(),
        &extra_dirs(&crate::settings::home()),
    );
    tracing::info!("PATH = {}", merged.to_string_lossy());
    // SAFETY: called from `main` before the GUI, the server and any worker thread start.
    unsafe { std::env::set_var("PATH", merged) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_missing_dirs_without_duplicates() {
        let home = Path::new("/Users/me");
        let current = OsString::from("/usr/bin:/bin:/opt/homebrew/bin");
        let shell = OsString::from("/Users/me/.npm/bin:/usr/bin");
        let merged = merge(&current, Some(&shell), &extra_dirs(home));
        let parts: Vec<_> = std::env::split_paths(&merged).collect();
        assert_eq!(
            parts,
            [
                "/usr/bin",
                "/bin",
                "/opt/homebrew/bin",
                "/Users/me/.npm/bin",
                "/usr/local/bin",
                "/Users/me/.local/bin"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn works_without_shell_path() {
        let merged = merge(&OsString::from("/usr/bin"), None, &[PathBuf::from("/x")]);
        assert_eq!(merged, OsString::from("/usr/bin:/x"));
    }
}
