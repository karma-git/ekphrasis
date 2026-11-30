//! One edit at a time per photo, inside this process and across processes (design §2).
//!
//! The web UI, the CLI and the MCP server may run at the same time on the same `data/`,
//! so the in-memory set is backed by an exclusive lock on `data/<id>/.lock`.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::sync::{Arc, Mutex};

use fs2::FileExt;

use crate::error::{Error, Result};
use crate::store::Root;

pub const LOCK_FILE: &str = ".lock";

#[derive(Default)]
pub struct PhotoLocks {
    held: Mutex<HashSet<String>>,
}

/// Held while a photo is being changed; released on drop.
pub struct PhotoGuard {
    locks: Arc<PhotoLocks>,
    pid: String,
    _file: File,
}

impl Drop for PhotoGuard {
    fn drop(&mut self) {
        let mut held = self.locks.held.lock().unwrap();
        // Release explicitly: a concurrent fork may briefly inherit the descriptor.
        // Keep the memory guard until the OS lock has been released.
        let _ = FileExt::unlock(&self._file);
        held.remove(&self.pid);
    }
}

impl PhotoLocks {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Take the photo or fail with `Error::Busy` at once; never waits.
    pub fn try_lock(self: &Arc<Self>, root: &Root, pid: &str) -> Result<PhotoGuard> {
        let dir = root.photo_dir(pid)?;
        if !self.held.lock().unwrap().insert(pid.to_owned()) {
            return Err(Error::Busy);
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(LOCK_FILE))
            .and_then(|f| f.try_lock_exclusive().map(|_| f));
        match file {
            Ok(file) => Ok(PhotoGuard {
                locks: Arc::clone(self),
                pid: pid.to_owned(),
                _file: file,
            }),
            Err(err) => {
                self.held.lock().unwrap().remove(pid);
                if err.kind() == fs2::lock_contended_error().kind() {
                    Err(Error::Busy)
                } else {
                    Err(err.into())
                }
            }
        }
    }

    /// Busy in this process or held by another one.
    pub fn is_busy(self: &Arc<Self>, root: &Root, pid: &str) -> bool {
        if self.held.lock().unwrap().contains(pid) {
            return true;
        }
        matches!(self.try_lock(root, pid), Err(Error::Busy))
    }
}
