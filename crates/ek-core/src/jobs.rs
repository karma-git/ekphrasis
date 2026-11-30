//! Background per-photo jobs: Codex edits, inpainting, background removal (port of `jobs.py`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

use crate::error::{Error, Result, BUSY_MESSAGE};
use crate::locks::{PhotoGuard, PhotoLocks};
use crate::meta::{Extra, PhotoMeta, Version};
use crate::store::{current_version, next_version_n, now, version, NewVersion, Root};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Running,
    Done,
    Error,
}

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub prompt: String,
    pub title: String,
    pub started: f64,
    pub status: JobStatus,
    pub log: Vec<String>,
    pub message: String,
    /// Version created by the job, once it is done.
    pub n: Option<u32>,
}

pub type JobRef = Arc<Mutex<Job>>;

/// What the job function gets: a log sink and a cancellation flag.
#[derive(Clone)]
pub struct JobCtx {
    job: JobRef,
    cancel: Arc<AtomicBool>,
    changes: watch::Sender<u64>,
}

impl JobCtx {
    pub fn log(&self, line: impl Into<String>) {
        self.job.lock().unwrap().log.push(line.into());
        bump(&self.changes);
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }
}

/// `fn(ctx, meta, base_version, out_name) -> (reply, extra fields for the new version)`.
pub type JobFn =
    Box<dyn FnOnce(&JobCtx, &PhotoMeta, &Version, &str) -> Result<(String, Extra)> + Send>;

pub struct JobRegistry {
    root: Root,
    locks: Arc<PhotoLocks>,
    jobs: Mutex<HashMap<String, (JobRef, Arc<AtomicBool>)>>,
    /// Generation counter: grows on every job start, log line, finish, `set_current`, `delete`.
    changes: watch::Sender<u64>,
}

/// Increment a generation counter, even when nobody listens.
pub fn bump(changes: &watch::Sender<u64>) {
    changes.send_modify(|v| *v = v.wrapping_add(1));
}

impl JobRegistry {
    pub fn new(root: Root, locks: Arc<PhotoLocks>) -> Arc<Self> {
        Arc::new(Self {
            root,
            locks,
            jobs: Mutex::new(HashMap::new()),
            changes: watch::channel(0).0,
        })
    }

    /// Receiver that sees the generation counter grow on every change.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Ids of photos with a running job.
    pub fn running(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .jobs
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, (job, _))| job.lock().unwrap().status == JobStatus::Running)
            .map(|(pid, _)| pid.clone())
            .collect();
        ids.sort();
        ids
    }

    pub fn root(&self) -> &Root {
        &self.root
    }

    pub fn locks(&self) -> &Arc<PhotoLocks> {
        &self.locks
    }

    pub fn get(&self, pid: &str) -> Option<JobRef> {
        self.jobs
            .lock()
            .unwrap()
            .get(pid)
            .map(|(j, _)| Arc::clone(j))
    }

    /// A web status response may consume a completed job, but never a replacement.
    pub fn remove_finished(&self, pid: &str, expected: &JobRef) {
        let mut jobs = self.jobs.lock().unwrap();
        if jobs.get(pid).is_some_and(|(job, _)| {
            Arc::ptr_eq(job, expected) && job.lock().unwrap().status != JobStatus::Running
        }) {
            jobs.remove(pid);
        }
    }

    /// Ask a running job to stop; the job function decides how fast it reacts.
    pub fn cancel(&self, pid: &str) {
        if let Some((_, flag)) = self.jobs.lock().unwrap().get(pid) {
            flag.store(true, Ordering::Relaxed);
        }
    }

    pub fn photo_busy(&self, pid: &str) -> bool {
        let running = self
            .get(pid)
            .is_some_and(|j| j.lock().unwrap().status == JobStatus::Running);
        running || self.locks.is_busy(&self.root, pid)
    }

    /// Make version `n` current; refused while the photo is busy.
    pub fn set_current(&self, pid: &str, n: u32) -> Result<()> {
        let _guard = self.locks.try_lock(&self.root, pid)?;
        let mut meta = self.root.load_meta(pid)?;
        version(&meta, n)?;
        meta.current = n;
        self.root.save_meta(&meta)?;
        bump(&self.changes);
        Ok(())
    }

    /// Delete the photo directory with every version; refused while the photo is busy.
    pub fn delete(&self, pid: &str) -> Result<()> {
        let guard = self.locks.try_lock(&self.root, pid)?;
        std::fs::remove_dir_all(self.root.photo_dir(pid)?)?;
        drop(guard);
        self.jobs.lock().unwrap().remove(pid);
        bump(&self.changes);
        Ok(())
    }

    /// Start `f` in a thread unless the photo is busy. Returns the running job, or an error job
    /// with the busy message. A missing photo or version is an error and starts nothing.
    pub fn start(
        self: &Arc<Self>,
        pid: &str,
        prompt: &str,
        title: &str,
        base_n: Option<u32>,
        f: JobFn,
    ) -> Result<JobRef> {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some((job, _)) = jobs.get(pid) {
            if job.lock().unwrap().status == JobStatus::Running {
                return Ok(Arc::clone(job));
            }
        }
        let job = Arc::new(Mutex::new(Job {
            prompt: prompt.to_owned(),
            title: title.to_owned(),
            started: now(),
            status: JobStatus::Running,
            log: Vec::new(),
            message: String::new(),
            n: None,
        }));
        let guard = match self.locks.try_lock(&self.root, pid) {
            Ok(g) => g,
            Err(Error::Busy) => {
                let mut j = job.lock().unwrap();
                j.status = JobStatus::Error;
                j.message = BUSY_MESSAGE.into();
                drop(j);
                return Ok(job);
            }
            Err(e) => return Err(e),
        };
        let meta = self.root.load_meta(pid)?;
        if let Some(n) = base_n {
            version(&meta, n)?;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        jobs.insert(pid.to_owned(), (Arc::clone(&job), Arc::clone(&cancel)));
        let ctx = JobCtx {
            job: Arc::clone(&job),
            cancel,
            changes: self.changes.clone(),
        };
        drop(jobs);
        bump(&self.changes);
        let this = Arc::clone(self);
        let pid = pid.to_owned();
        std::thread::spawn(move || this.run(&pid, ctx, f, base_n, guard));
        Ok(job)
    }

    fn run(&self, pid: &str, ctx: JobCtx, f: JobFn, base_n: Option<u32>, guard: PhotoGuard) {
        let started = Instant::now();
        let mut out_path = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let meta = self.root.load_meta(pid)?;
            let base = match base_n {
                Some(n) => version(&meta, n)?,
                None => current_version(&meta)?,
            }
            .clone();
            let n = next_version_n(&meta);
            let out_name = format!("v{n}.png");
            let candidate = self.root.photo_dir(pid)?.join(&out_name);
            if candidate.symlink_metadata().is_ok() {
                return Err(Error::BadInput("output already exists".into()));
            }
            out_path = Some(candidate);
            let (reply, extra) = f(&ctx, &meta, &base, &out_name)?;
            if ctx.cancelled() {
                return Err(Error::Cancelled("Отменено".into()));
            }
            let prompt = ctx.job.lock().unwrap().prompt.clone();
            self.root.add_version(
                pid,
                NewVersion {
                    n,
                    file: out_name,
                    parent: base.n,
                    prompt,
                    reply: reply.clone(),
                    seconds: started.elapsed().as_secs_f64().round() as u64,
                    extra,
                },
            )?;
            Ok((n, reply))
        }))
        .unwrap_or_else(|_| Err(Error::Codex("worker panicked".into())));
        if result.is_err() {
            if let Some(path) = out_path.filter(|p| p.exists()) {
                let _ = std::fs::remove_file(path);
            }
        }
        drop(guard);
        let mut job = ctx.job.lock().unwrap();
        match result {
            Ok((n, reply)) => {
                job.status = JobStatus::Done;
                job.message = reply;
                job.n = Some(n);
            }
            Err(err) => {
                job.status = JobStatus::Error;
                job.message = err.to_string();
                let line = format!("✖ {}", job.message);
                job.log.push(line);
            }
        }
        drop(job);
        bump(&self.changes);
    }
}

/// Block until the job leaves `Running`; returns a snapshot.
pub fn wait(job: &JobRef, timeout: Duration) -> Job {
    let deadline = Instant::now() + timeout;
    loop {
        let snapshot = job.lock().unwrap().clone();
        if snapshot.status != JobStatus::Running || Instant::now() >= deadline {
            return snapshot;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fixture_root, TestRoot};
    use std::sync::mpsc;

    const PID: &str = "a1b2c3d4e5f6";
    const OTHER: &str = "0f1e2d3c4b5a";
    const SECOND: Duration = Duration::from_secs(5);

    fn setup() -> (TestRoot, Arc<JobRegistry>) {
        let t = fixture_root();
        let reg = JobRegistry::new(Root::new(t.path()), PhotoLocks::new());
        (t, reg)
    }

    /// For starts that must never run the function.
    fn never_runs() -> JobFn {
        Box::new(|_, _, _, _| panic!("job function must not run"))
    }

    /// A job that blocks until the test lets it go.
    fn gated() -> (JobFn, mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let f: JobFn = Box::new(move |_, _, _, _| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(SECOND).unwrap();
            Ok(("done".into(), Extra::new()))
        });
        (f, entered_rx, release_tx)
    }

    #[test]
    fn job_creates_version_from_base_and_releases_lock() {
        let (t, reg) = setup();
        let dir = t.path().join("data").join(PID);
        let job = reg
            .start(
                PID,
                "новая",
                "t",
                Some(2),
                Box::new(move |ctx, _meta, base, out| {
                    ctx.log("работаю");
                    assert_eq!(base.n, 2);
                    std::fs::write(dir.join(out), b"x")?;
                    Ok(("готово".into(), Extra::new()))
                }),
            )
            .unwrap();
        let done = wait(&job, SECOND);
        assert_eq!(done.status, JobStatus::Done, "{:?}", done.log);
        assert_eq!(done.n, Some(4));
        let meta = reg.root().load_meta(PID).unwrap();
        let v = meta.versions.last().unwrap();
        assert_eq!(
            (v.n, v.parent, v.prompt.as_deref()),
            (4, Some(2), Some("новая"))
        );
        assert_eq!(meta.current, 4);
        assert!(!reg.photo_busy(PID));
    }

    #[test]
    fn second_start_reuses_running_job_and_other_photos_run() {
        let (_t, reg) = setup();
        let (f, entered, release) = gated();
        let first = reg.start(PID, "a", "t", None, f).unwrap();
        entered.recv_timeout(SECOND).unwrap();
        let again = reg.start(PID, "b", "t", None, never_runs()).unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert!(reg.photo_busy(PID));

        let (f2, entered2, release2) = gated();
        let other = reg.start(OTHER, "c", "t", None, f2).unwrap();
        entered2.recv_timeout(SECOND).unwrap();
        release2.send(()).unwrap();
        assert_eq!(wait(&other, SECOND).status, JobStatus::Done);

        release.send(()).unwrap();
        assert_eq!(wait(&first, SECOND).status, JobStatus::Done);
        assert!(!reg.photo_busy(PID));
    }

    #[test]
    fn busy_lock_gives_error_job() {
        let (_t, reg) = setup();
        let guard = reg.locks().try_lock(reg.root(), PID).unwrap();
        let job = reg.start(PID, "a", "t", None, never_runs()).unwrap();
        let j = job.lock().unwrap().clone();
        assert_eq!(j.status, JobStatus::Error);
        assert_eq!(j.message, BUSY_MESSAGE);
        drop(guard);
        assert!(!reg.photo_busy(PID));
    }

    #[test]
    fn failure_keeps_meta_removes_partial_file_and_releases_lock() {
        let (t, reg) = setup();
        let dir = t.path().join("data").join(PID);
        let job = reg
            .start(
                PID,
                "a",
                "t",
                None,
                Box::new(move |_, _, _, out| {
                    std::fs::write(dir.join(out), b"half")?;
                    Err(Error::Codex("сломалось".into()))
                }),
            )
            .unwrap();
        let j = wait(&job, SECOND);
        assert_eq!(j.status, JobStatus::Error);
        assert_eq!(j.message, "сломалось");
        assert_eq!(j.log.last().unwrap(), "✖ сломалось");
        assert!(!t.path().join("data").join(PID).join("v4.png").exists());
        assert_eq!(reg.root().load_meta(PID).unwrap().current, 3);
        assert!(!reg.photo_busy(PID));
    }

    #[test]
    fn select_and_delete_are_refused_while_busy() {
        let (_t, reg) = setup();
        let (f, entered, release) = gated();
        let job = reg.start(PID, "a", "t", None, f).unwrap();
        entered.recv_timeout(SECOND).unwrap();
        let before = reg.root().load_meta(PID).unwrap();
        assert!(matches!(reg.set_current(PID, 1), Err(Error::Busy)));
        assert!(matches!(reg.delete(PID), Err(Error::Busy)));
        assert_eq!(reg.root().load_meta(PID).unwrap(), before);
        release.send(()).unwrap();
        wait(&job, SECOND);

        reg.set_current(PID, 1).unwrap();
        assert_eq!(reg.root().load_meta(PID).unwrap().current, 1);
        assert!(matches!(reg.set_current(PID, 99), Err(Error::NotFound(_))));
        reg.delete(PID).unwrap();
        assert!(matches!(reg.root().load_meta(PID), Err(Error::NotFound(_))));
        assert!(reg.get(PID).is_none());
    }

    #[test]
    fn missing_photo_or_version_starts_nothing() {
        let (_t, reg) = setup();
        assert!(matches!(
            reg.start("ffffffffffff", "a", "t", None, never_runs()),
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            reg.start(PID, "a", "t", Some(42), never_runs()),
            Err(Error::NotFound(_))
        ));
        assert!(reg.get(PID).is_none());
        assert!(!reg.photo_busy(PID));
    }

    #[test]
    fn panicking_worker_cleans_up_and_reports_error() {
        let (t, reg) = setup();
        let dir = t.path().join("data").join(PID);
        let job = reg
            .start(
                PID,
                "a",
                "t",
                None,
                Box::new(move |_, _, _, out| {
                    std::fs::write(dir.join(out), b"partial")?;
                    panic!("fake panic");
                }),
            )
            .unwrap();
        assert_eq!(wait(&job, SECOND).status, JobStatus::Error);
        assert!(!reg.photo_busy(PID));
        assert!(!t.path().join("data").join(PID).join("v4.png").exists());
    }

    #[test]
    fn cancel_discards_result() {
        let (t, reg) = setup();
        let dir = t.path().join("data").join(PID);
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let job = reg
            .start(
                PID,
                "a",
                "t",
                None,
                Box::new(move |ctx, _, _, out| {
                    go_rx.recv_timeout(SECOND).unwrap();
                    assert!(ctx.cancelled());
                    std::fs::write(dir.join(out), b"x")?;
                    Ok(("late".into(), Extra::new()))
                }),
            )
            .unwrap();
        reg.cancel(PID);
        go_tx.send(()).unwrap();
        let j = wait(&job, SECOND);
        assert_eq!(
            (j.status, j.message.as_str()),
            (JobStatus::Error, "Отменено")
        );
        assert_eq!(reg.root().load_meta(PID).unwrap().current, 3);
        assert!(!t.path().join("data").join(PID).join("v4.png").exists());
    }

    const PROBE_ENV: &str = "PC_LOCK_PROBE_ROOT";

    /// Runs only when re-invoked by `other_process_sees_busy`: exits 3 when busy, 0 when free.
    #[test]
    fn lock_probe() {
        if let Some(root) = std::env::var_os(PROBE_ENV) {
            let locks = PhotoLocks::new();
            let code = match locks.try_lock(&Root::new(root), PID) {
                Err(Error::Busy) => 3,
                Ok(_) => 0,
                Err(_) => 1,
            };
            std::process::exit(code);
        }
    }

    #[test]
    fn other_process_sees_busy() {
        let (t, reg) = setup();
        let probe = || {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "jobs::tests::lock_probe", "--test-threads=1"])
                .env(PROBE_ENV, t.path())
                .output()
                .unwrap()
                .status
                .code()
        };
        let guard = reg.locks().try_lock(reg.root(), PID).unwrap();
        assert_eq!(probe(), Some(3));
        drop(guard);
        assert_eq!(probe(), Some(0));
    }

    #[test]
    fn changes_grow_on_start_log_finish_set_current_and_delete() {
        let (_t, reg) = setup();
        let rx = reg.subscribe();
        let gen = || *rx.borrow();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (logged_tx, logged_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let before = gen();
        let job = reg
            .start(
                PID,
                "a",
                "t",
                None,
                Box::new(move |ctx, _, _, _| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(SECOND).unwrap();
                    ctx.log("строка");
                    logged_tx.send(()).unwrap();
                    release_rx.recv_timeout(SECOND).unwrap();
                    Ok(("готово".into(), Extra::new()))
                }),
            )
            .unwrap();
        entered_rx.recv_timeout(SECOND).unwrap();
        let started = gen();
        assert!(started > before, "start");
        assert_eq!(reg.running(), vec![PID.to_owned()]);
        release_tx.send(()).unwrap();
        logged_rx.recv_timeout(SECOND).unwrap();
        let logged = gen();
        assert!(logged > started, "log");
        release_tx.send(()).unwrap();
        let done = wait(&job, SECOND);
        assert_eq!(done.status, JobStatus::Done, "{:?}", done.log);
        // The counter is bumped after the status flips; give the worker a moment.
        let deadline = Instant::now() + SECOND;
        while gen() == logged && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let finished = gen();
        assert!(finished > logged, "finish");
        assert!(reg.running().is_empty());
        reg.set_current(PID, 1).unwrap();
        let current = gen();
        assert!(current > finished, "set_current");
        reg.delete(PID).unwrap();
        assert!(gen() > current, "delete");
    }

    #[test]
    fn running_ignores_finished_jobs() {
        let (t, reg) = setup();
        let dir = t.path().join("data").join(OTHER);
        let job = reg
            .start(
                OTHER,
                "b",
                "t",
                None,
                Box::new(move |_, _, _, out| {
                    std::fs::write(dir.join(out), b"x")?;
                    Ok(("ok".into(), Extra::new()))
                }),
            )
            .unwrap();
        assert_eq!(wait(&job, SECOND).status, JobStatus::Done);
        assert!(reg.running().is_empty());
    }
}
