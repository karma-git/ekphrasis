//! Change notifications for the UI (requirements R4.6, R6.3, R10.7, R11.3, design §5.2).
//!
//! Jobs, styles and batches publish generation counters; the disk watcher catches changes
//! made by the browser, the CLI or another process. Bursts are coalesced.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use iced::futures::{SinkExt, Stream};
use iced::Subscription;
use lumo::app::App;
use notify::{RecursiveMode, Watcher};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Jobs,
    Styles,
    Disk,
}

/// At most one UI message per source per this interval.
pub const COALESCE: Duration = Duration::from_millis(33);
/// The disk watcher waits for a quiet moment this long.
pub const DISK_QUIET: Duration = Duration::from_millis(300);

/// What a subscription watches; a new `epoch` (new root) restarts it.
#[derive(Clone)]
pub struct Watch {
    pub epoch: u64,
    pub app: App,
}

impl Hash for Watch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.epoch.hash(state);
    }
}

pub fn changes(watch: Watch) -> Subscription<Source> {
    Subscription::run_with(watch, stream)
}

fn stream(watch: &Watch) -> impl Stream<Item = Source> + use<> {
    let app = watch.app.clone();
    iced::stream::channel(16, async move |mut out| {
        let mut jobs = app.jobs.subscribe();
        let mut styles = app.styles.subscribe();
        let (disk_tx, mut disk) = mpsc::unbounded_channel();
        let _watcher = watch_disk(vec![app.root.data(), app.root.styles()], disk_tx);
        let mut jobs_pending = false;
        let mut styles_pending = false;
        let mut disk_due = None;
        let mut flush = tokio::time::interval(COALESCE);
        flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                r = jobs.changed() => {
                    if r.is_err() { break; }
                    jobs_pending = true;
                }
                r = styles.changed() => {
                    if r.is_err() { break; }
                    styles_pending = true;
                }
                Some(()) = disk.recv() => {
                    disk_due = Some(tokio::time::Instant::now() + DISK_QUIET);
                }
                _ = flush.tick() => {
                    let disk_ready = disk_due.is_some_and(|due| due <= tokio::time::Instant::now());
                    if disk_ready {
                        disk_due = None;
                    }
                    for (source, ready) in [
                        (Source::Jobs, std::mem::take(&mut jobs_pending)),
                        (Source::Styles, std::mem::take(&mut styles_pending)),
                        (Source::Disk, disk_ready),
                    ] {
                        if ready && out.send(source).await.is_err() {
                            return;
                        }
                    }
                }
            }
        }
    })
}

/// Start a recursive watcher; events arrive as `()`; dropping the watcher stops it.
pub fn watch_disk(
    paths: Vec<PathBuf>,
    tx: mpsc::UnboundedSender<()>,
) -> Option<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event {
            // Our own lock and temp files are noise.
            if event
                .paths
                .iter()
                .all(|p| p.extension().is_some_and(|e| e == "tmp" || e == "lock"))
            {
                return;
            }
            let _ = tx.send(());
        }
    })
    .map_err(|e| tracing::warn!("watcher: {e}"))
    .ok()?;
    for path in paths {
        if let Err(e) = watcher.watch(&path, RecursiveMode::Recursive) {
            tracing::warn!("watch {}: {e}", path.display());
        }
    }
    Some(watcher)
}

/// Things from outside iced: menu clicks and second launches.
#[derive(Debug, Clone, PartialEq)]
pub enum External {
    #[cfg(target_os = "macos")]
    Menu(String),
    Activate,
    #[cfg(target_os = "macos")]
    Color(String),
    #[cfg(target_os = "macos")]
    Pinch {
        delta: f32,
        x: f32,
        y: f32,
    },
}

type Channel = (
    mpsc::UnboundedSender<External>,
    Mutex<Option<mpsc::UnboundedReceiver<External>>>,
);

fn channel() -> &'static Channel {
    static CHANNEL: OnceLock<Channel> = OnceLock::new();
    CHANNEL.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded_channel();
        (tx, Mutex::new(Some(rx)))
    })
}

pub fn external_sender() -> mpsc::UnboundedSender<External> {
    channel().0.clone()
}

/// Forward muda menu clicks into the external channel.
#[cfg(target_os = "macos")]
pub fn forward_menu_events() {
    let tx = external_sender();
    muda::MenuEvent::set_event_handler(Some(move |e: muda::MenuEvent| {
        let _ = tx.send(External::Menu(e.id().0.clone()));
    }));
}

pub fn external() -> Subscription<External> {
    Subscription::run(external_stream)
}

fn external_stream() -> impl Stream<Item = External> {
    iced::stream::channel(16, async move |mut out| {
        let Some(mut rx) = channel().1.lock().unwrap().take() else {
            return;
        };
        while let Some(e) = rx.recv().await {
            if out.send(e).await.is_err() {
                break;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_app, PID};
    use iced::futures::StreamExt;

    #[tokio::test(flavor = "multi_thread")]
    async fn simultaneous_job_and_style_changes_are_both_delivered() {
        let (_t, app) = fake_app();
        let mut changes = Box::pin(stream(&Watch {
            epoch: 0,
            app: app.clone(),
        }));
        let _ = tokio::time::timeout(Duration::from_millis(100), changes.next()).await;
        let job = app
            .jobs
            .start(
                PID,
                "p",
                "t",
                None,
                Box::new(|_, _, _, _| Err(lumo_core::Error::Codex("stop".into()))),
            )
            .unwrap();
        lumo_core::jobs::wait(&job, Duration::from_secs(5));
        app.styles.bump();
        let mut seen = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !seen.contains(&Source::Jobs) || !seen.contains(&Source::Styles) {
                seen.push(changes.next().await.expect("stream stays open"));
            }
        })
        .await
        .expect("both sources delivered");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn disk_and_job_changes_arrive_coalesced() {
        let (_t, app) = fake_app();
        let mut s = Box::pin(stream(&Watch {
            epoch: 0,
            app: app.clone(),
        }));
        // The stream starts on first poll; let it start the watcher.
        let _ = tokio::time::timeout(Duration::from_millis(500), s.next()).await;
        let meta = app.root.photo_dir(PID).unwrap().join("meta.json");
        let text = std::fs::read(&meta).unwrap();
        std::fs::write(&meta, text).unwrap();
        let got = tokio::time::timeout(Duration::from_secs(2), s.next())
            .await
            .expect("disk change within 2 s");
        assert_eq!(got, Some(Source::Disk));

        // 100 job log lines in a burst (plus the files the job writes) give only a few messages.
        let job = app
            .jobs
            .start(
                PID,
                "p",
                "t",
                None,
                Box::new(|ctx, _, _, _| {
                    for i in 0..100 {
                        ctx.log(format!("{i}"));
                    }
                    Err(lumo_core::Error::Codex("stop".into()))
                }),
            )
            .unwrap();
        lumo_core::jobs::wait(&job, Duration::from_secs(5));
        let mut count = 0;
        while let Ok(Some(_)) = tokio::time::timeout(Duration::from_millis(1000), s.next()).await {
            count += 1;
        }
        assert!((1..=4).contains(&count), "{count} messages");
    }
}
