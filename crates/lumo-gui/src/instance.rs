//! One running app per user (requirement R1.6, design §4.2).
//!
//! The first process listens on a unix socket. A second process sends `activate` and exits;
//! the first brings its window to the front.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub enum Acquired {
    /// We are the only instance; `activations` gets a value per later launch.
    First(Instance),
    /// Another instance was told to come forward.
    AlreadyRunning,
}

pub struct Instance {
    path: PathBuf,
    pub activations: mpsc::Receiver<()>,
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn socket_path(dir: &Path) -> PathBuf {
    dir.join("instance.sock")
}

pub fn acquire(dir: &Path) -> std::io::Result<Acquired> {
    std::fs::create_dir_all(dir)?;
    let path = socket_path(dir);
    if let Ok(mut stream) = UnixStream::connect(&path) {
        stream.write_all(b"activate\n")?;
        return Ok(Acquired::AlreadyRunning);
    }
    // Nobody answers: a stale socket from a crashed run.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut line = String::new();
                if BufReader::new(stream).read_line(&mut line).is_ok()
                    && line.trim() == "activate"
                    && tx.send(()).is_err()
                {
                    break;
                }
            }
        })?;
    Ok(Acquired::First(Instance {
        path,
        activations: rx,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Unix socket paths are limited to ~104 bytes; the default temp dir can be longer.
    fn short_dir() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("lumo-")
            .tempdir_in("/tmp")
            .unwrap()
    }

    #[test]
    fn second_launch_activates_first() {
        let t = short_dir();
        let Acquired::First(first) = acquire(t.path()).unwrap() else {
            panic!("first launch must own the socket");
        };
        assert!(matches!(
            acquire(t.path()).unwrap(),
            Acquired::AlreadyRunning
        ));
        first
            .activations
            .recv_timeout(Duration::from_secs(2))
            .expect("activate");
    }

    #[test]
    fn stale_socket_is_replaced() {
        let t = short_dir();
        // A socket file nobody listens on.
        drop(UnixListener::bind(socket_path(t.path())).unwrap());
        assert!(socket_path(t.path()).exists());
        assert!(matches!(acquire(t.path()).unwrap(), Acquired::First(_)));
    }
}
