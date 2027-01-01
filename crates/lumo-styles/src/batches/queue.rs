//! Durable style batches. Only the holder of a batch's OS lock may schedule work
//! or update its JSON. An interrupted run requires explicit user confirmation.
use super::{samples, Batch, BatchItem, BatchRef, Batches, Styles};
use crate::service::{Settings, StyleGuard};
use fs2::FileExt;
use lumo_codex::runner::Role;
use lumo_core::meta::{read_json, write_json, StyleMeta};
use lumo_core::store::{checked_id, current_version, new_id, now, version};
use lumo_core::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::File;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Pausing,
    Paused,
    Review,
    Cancelling,
    Cancelled,
    Done,
    RolledBack,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Pause,
    Resume,
    Cancel,
    Retry,
    Approve,
    Rollback,
}

impl Batch {
    pub fn status(&self) -> &'static str {
        match self.state {
            State::Running | State::Pausing | State::Cancelling => "running",
            State::Paused => "paused",
            State::Review => "review",
            State::Cancelled => "cancelled",
            State::RolledBack => "rolled_back",
            State::Done if self.failed() => "error",
            State::Done => "done",
        }
    }

    pub fn failed(&self) -> bool {
        self.items.iter().any(|item| item.status == "error")
    }

    fn finish(&mut self) {
        self.state = match self.state {
            State::Cancelling => {
                for item in &mut self.items {
                    if matches!(item.status.as_str(), "queued" | "running") {
                        item.status = "error".into();
                        item.message = "Cancelled".into();
                    }
                }
                State::Cancelled
            }
            _ if self
                .items
                .iter()
                .any(|item| item.status == "queued" && (!self.testing || item.sample)) =>
            {
                State::Paused
            }
            _ if self.testing => State::Review,
            _ => State::Done,
        };
        self.done = matches!(self.state, State::Done | State::Cancelled);
    }
}

impl Batches {
    pub fn new(styles: Arc<Styles>) -> Arc<Self> {
        Arc::new(Self {
            styles,
            items: Mutex::default(),
        })
    }

    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.styles.subscribe()
    }

    /// Just the batches owned by this process, for shutdown and busy indicators.
    pub fn running(&self) -> Vec<String> {
        let mut ids: Vec<_> = self.items.lock().unwrap().keys().cloned().collect();
        ids.sort();
        ids
    }

    fn dir(&self) -> PathBuf {
        self.styles.root.base().join("batches")
    }

    fn lock(&self, id: &str) -> Result<File> {
        let path = self.dir().join(format!("{}.lock", checked_id(id)?));
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        file.try_lock_exclusive().map_err(|e| {
            if e.kind() == fs2::lock_contended_error().kind() {
                Error::Busy
            } else {
                Error::Io(e)
            }
        })?;
        Ok(file)
    }

    fn save(&self, batch: &Batch) -> Result<()> {
        let path = self.dir().join(format!("{}.json", checked_id(&batch.id)?));
        write_json(&path, batch)
    }

    pub(super) fn checkpoint(&self, batch: &mut Batch) {
        if let Err(e) = self.save(batch) {
            batch.queue_error = Some(e.to_string());
            if batch.state == State::Running {
                batch.state = State::Pausing;
            }
        }
    }

    fn read(&self, id: &str, recover: bool) -> Result<Batch> {
        let path = self.dir().join(format!("{}.json", checked_id(id)?));
        let mut b: Batch = read_json(&path)?;
        if b.id != id {
            return Err(Error::BadInput("batch ID mismatch".into()));
        }
        // A live process holds the lock from the first save through the final
        // checkpoint. Otherwise any worker in this snapshot was interrupted.
        if recover && b.status() == "running" {
            for item in &mut b.items {
                if item.status == "running" {
                    item.status = "queued".into();
                    item.phase.clear();
                }
            }
            b.finish();
        }
        Ok(b)
    }

    pub fn get(&self, id: &str) -> Option<BatchRef> {
        if let Some((batch, _)) = self.items.lock().unwrap().get(id) {
            return Some(Arc::clone(batch));
        }
        checked_id(id).ok()?;
        if !self.dir().join(format!("{id}.json")).is_file() {
            return None;
        }
        let lock = self.lock(id);
        let b = self.read(id, lock.is_ok()).ok()?;
        Some(Arc::new(Mutex::new(b)))
    }

    pub fn list(&self) -> Vec<Batch> {
        let mut values = Vec::new();
        if let Ok(files) = std::fs::read_dir(self.dir()) {
            for file in files.flatten() {
                let name = file.file_name();
                let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                    continue;
                };
                if let Some(b) = self.get(id) {
                    values.push(b.lock().unwrap().clone());
                }
            }
        }
        values.sort_by(|a, b| b.created.total_cmp(&a.created));
        values
    }

    /// Approval and resume must use the same style that produced the first results.
    fn style(&self, sid: &str) -> Result<(StyleGuard, StyleMeta, [u8; 32])> {
        let guard = self.styles.read_lock(sid)?;
        let style = self.styles.root.load_style(sid)?;
        if style.status != "ready" || style.id != sid {
            return Err(Error::BadInput("style is not ready".into()));
        }
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(&style)?);
        // A sample approval must not send the remaining photos to a different
        // service after a restart. Only the digest enters the batch file.
        if style.kind.as_deref() == Some("generative") {
            let qa = Settings::from_style(&style).qa;
            for role in [Role::Image, Role::Vision] {
                if role == Role::Vision && !qa {
                    continue;
                }
                if let Some(route) = self.styles.runner.batch_route(role)? {
                    hash.update(format!("\0{role:?}\0{route}"));
                }
            }
        }
        if let Some(file) = match style.kind.as_deref() {
            Some("script") => Some("style.json"),
            Some("lut") => Some("style.cube"),
            _ => None,
        } {
            hash.update(std::fs::read(self.styles.root.style_dir(sid)?.join(file))?);
        }
        Ok((guard, style, hash.finalize().into()))
    }

    pub fn start(
        self: &Arc<Self>,
        sid: &str,
        pids: &[String],
        from_original: bool,
    ) -> Result<BatchRef> {
        self.start_with_test(sid, pids, from_original, false)
    }

    pub fn start_with_test(
        self: &Arc<Self>,
        sid: &str,
        pids: &[String],
        from_original: bool,
        test_first: bool,
    ) -> Result<BatchRef> {
        let (guard, style, digest) = self.style(sid)?;
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for pid in pids {
            if !seen.insert(pid) {
                continue;
            }
            let meta = match self.styles.root.load_meta(pid) {
                Ok(meta) => meta,
                Err(Error::NotFound(_)) => continue,
                Err(e) => return Err(e),
            };
            let base = if from_original {
                version(&meta, 0)?
            } else {
                current_version(&meta)?
            };
            items.push(BatchItem {
                sample: false,
                base: base.n,
                previous: meta.current,
                base_file: base.file.clone(),
                pid: pid.clone(),
                name: meta.name,
                status: "queued".into(),
                n: None,
                message: String::new(),
                seconds: None,
                log: Vec::new(),
                score: None,
                attempts: Vec::new(),
                phase: String::new(),
            });
        }
        let testing = test_first && !items.is_empty();
        if testing {
            samples::select(&self.styles.root, &mut items)?;
        }
        std::fs::create_dir_all(self.dir())?;
        let id = new_id();
        let lock = self.lock(&id)?;
        let b = Batch {
            id,
            style_id: sid.into(),
            style_name: style.name.clone(),
            style_digest: digest,
            from_original,
            testing,
            state: State::Running,
            queue_error: None,
            done: false,
            items,
            created: now(),
        };
        self.launch(b, lock, guard, style)
    }

    pub fn cancel(self: &Arc<Self>, id: &str) {
        let _ = self.control(id, Action::Cancel);
    }

    pub fn control(self: &Arc<Self>, id: &str, action: Action) -> Result<()> {
        if let Some((batch, token)) = self.items.lock().unwrap().get(id) {
            let mut b = batch.lock().unwrap();
            match action {
                Action::Pause if b.state == State::Running => b.state = State::Pausing,
                Action::Cancel => {
                    b.state = State::Cancelling;
                    token.cancel();
                }
                _ => return Err(Error::Busy),
            }
            self.checkpoint(&mut b);
            self.styles.bump();
            return Ok(());
        }
        let lock = self.lock(id)?;
        let mut b = self.read(id, true)?;
        match (action, b.state) {
            (Action::Cancel, State::Paused | State::Review) => {
                b.state = State::Cancelling;
                b.finish();
            }
            (Action::Rollback, State::Review | State::Paused | State::Cancelled) if b.testing => {
                self.rollback(&b)?;
                b.state = State::RolledBack;
                b.done = true;
            }
            (Action::Approve, State::Review) if !b.failed() => b.testing = false,
            (Action::Resume, State::Paused) => {}
            (Action::Retry, State::Review | State::Done) if b.failed() => {
                for item in &mut b.items {
                    if item.status == "error" {
                        item.status = "queued".into();
                        item.message.clear();
                        item.log.clear();
                        item.attempts.clear();
                        item.seconds = None;
                        item.score = None;
                    }
                }
            }
            _ => {
                return Err(Error::BadInput(format!(
                    "cannot {action:?} batch in {:?}",
                    b.state
                )))
            }
        }
        if matches!(b.state, State::Cancelled | State::RolledBack) {
            self.save(&b)?;
            self.styles.bump();
        } else {
            let (guard, style, digest) = self.style(&b.style_id)?;
            if b.style_digest != digest {
                return Err(Error::BadInput(
                    "Style or provider changed, restore it or start a new batch".into(),
                ));
            }
            self.launch(b, lock, guard, style)?;
        }
        Ok(())
    }

    /// Restore the previous selection only if the test result is still selected.
    /// Existing branches, later edits and the test images remain recoverable.
    fn rollback(&self, b: &Batch) -> Result<()> {
        let root = &self.styles.root;
        let mut changes = Vec::new();
        for item in b.items.iter().filter(|i| i.sample) {
            let guard = self.styles.photo_locks.try_lock(root, &item.pid)?;
            let mut meta = root.load_meta(&item.pid)?;
            let current = current_version(&meta)?;
            if current.extra.get("batch_id").and_then(|v| v.as_str()) == Some(&b.id) {
                version(&meta, item.previous)?;
                meta.current = item.previous;
                changes.push((guard, meta));
            }
        }
        for (_, meta) in &changes {
            root.save_meta(meta)?;
        }
        Ok(())
    }

    fn launch(
        self: &Arc<Self>,
        mut b: Batch,
        lock: File,
        guard: StyleGuard,
        style: StyleMeta,
    ) -> Result<BatchRef> {
        b.queue_error = None;
        b.done = false;
        b.state = State::Running;
        self.save(&b)?;
        let id = b.id.clone();
        let batch = Arc::new(Mutex::new(b));
        let token = CancellationToken::new();
        self.items
            .lock()
            .unwrap()
            .insert(id.clone(), (batch.clone(), token.clone()));
        let store = self.clone();
        let shared = batch.clone();
        tokio::spawn(async move {
            // Reserve at most two photos. Pause drains active work, leaving
            // untouched photos and unapproved samples safely on disk.
            tokio::join!(
                store.worker(&shared, &style, &token),
                store.worker(&shared, &style, &token)
            );
            let mut active = store.items.lock().unwrap();
            let mut b = shared.lock().unwrap();
            b.finish();
            store.checkpoint(&mut b);
            active.remove(&id);
            drop((guard, lock));
            store.styles.bump();
        });
        self.styles.bump();
        Ok(batch)
    }

    async fn worker(
        self: &Arc<Self>,
        batch: &BatchRef,
        style: &StyleMeta,
        token: &CancellationToken,
    ) {
        loop {
            let index = {
                let mut b = batch.lock().unwrap();
                if b.state != State::Running {
                    return;
                }
                let Some(i) = b
                    .items
                    .iter()
                    .position(|item| item.status == "queued" && (!b.testing || item.sample))
                else {
                    return;
                };
                b.items[i].status = "running".into();
                self.checkpoint(&mut b);
                i
            };
            self.styles.bump();
            self.apply_item(batch.clone(), index, style, token.clone())
                .await;
        }
    }
}
