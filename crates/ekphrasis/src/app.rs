//! State shared by the web UI, the CLI and the MCP server.

use std::sync::Arc;

use ek_core::jobs::JobRegistry;
use ek_core::locks::PhotoLocks;
use ek_core::store::Root;

#[derive(Clone)]
pub struct App {
    pub root: Root,
    pub jobs: Arc<JobRegistry>,
    pub styles: Arc<ek_styles::service::Styles>,
    pub batches: Arc<ek_styles::batches::Batches>,
    pub runner: Arc<dyn ek_codex::runner::CodexRunner>,
    pub segmenter: Arc<dyn ek_masks::runtime::Segmenter>,
}

impl App {
    pub fn start_edit(
        &self,
        pid: &str,
        prompt: &str,
        base: Option<u32>,
    ) -> ek_core::Result<ek_core::jobs::JobRef> {
        use ek_codex::runner::{edit_prompt, finish_edit, generated_dir, Log, Request};
        use ek_core::{store::branch_history, Error};
        use tokio_util::sync::CancellationToken;
        if prompt.trim().is_empty() {
            return Err(Error::BadInput("empty prompt".into()));
        }
        if self.jobs.photo_busy(pid) {
            return Err(Error::Busy);
        }
        let root = self.root.clone();
        let runner = Arc::clone(&self.runner);
        let text = prompt.trim().to_owned();
        self.jobs.start(
            pid,
            prompt,
            "Редактирую…",
            base,
            Box::new(move |ctx, meta, base, out| {
                let dir = root.photo_dir(&meta.id)?;
                let history = branch_history(meta, base.n)?;
                let request = Request::new(
                    &dir,
                    edit_prompt(&base.file, out, &text, &history, renderer().as_deref()),
                    vec![dir.join(&base.file)],
                );
                let sink = ctx.clone();
                let log: Log = Arc::new(move |line| sink.log(line));
                let cancel = CancellationToken::new();
                let signal = cancel.clone();
                let monitor = ctx.clone();
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?;
                let run = runtime.block_on(async {
                    let watcher = tokio::spawn(async move {
                        loop {
                            if monitor.cancelled() {
                                signal.cancel();
                                break;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        }
                    });
                    let result = runner.run(request, cancel, Some(Arc::clone(&log))).await;
                    watcher.abort();
                    result
                })?;
                let extra = crate::service::edit_metadata(&dir, out, run.started);
                finish_edit(&run, &dir, out, generated_dir().as_deref(), Some(&log))?;
                Ok((
                    if run.last_message.is_empty() {
                        "Done".into()
                    } else {
                        run.last_message
                    },
                    extra,
                ))
            }),
        )
    }

    pub fn new(root: Root) -> ek_core::Result<Self> {
        let segmenter = Arc::new(ek_masks::runtime::OrtSegmenter::new(root.clone()));
        Self::with_dependencies(
            root,
            Arc::new(ek_codex::runner::ProcessRunner::default()),
            segmenter,
        )
    }

    pub fn with_dependencies(
        root: Root,
        runner: Arc<dyn ek_codex::runner::CodexRunner>,
        segmenter: Arc<dyn ek_masks::runtime::Segmenter>,
    ) -> ek_core::Result<Self> {
        root.ensure_dirs()?;
        let jobs = JobRegistry::new(root.clone(), PhotoLocks::new());
        let mut styles = ek_styles::service::Styles::new(root.clone(), Arc::clone(&runner));
        Arc::get_mut(&mut styles)
            .expect("new style service")
            .photo_locks = Arc::clone(jobs.locks());
        Arc::get_mut(&mut styles)
            .expect("new style service")
            .renderer = renderer();
        let engine = Arc::clone(&segmenter);
        Arc::get_mut(&mut styles)
            .expect("new style service")
            .resolve_mask = Arc::new(move |source, image| {
            ek_masks::segment::recipe_mask(engine.as_ref(), source, image)
        });
        let batches = ek_styles::batches::Batches::new(Arc::clone(&styles));
        Ok(Self {
            root,
            jobs,
            styles,
            batches,
            runner,
            segmenter,
        })
    }
}

/// The `ekphrasis` binary Codex calls to render recipes (`style-render`).
/// Only a real binary qualifies: under `cargo test` the current exe is a test harness.
pub fn renderer() -> Option<std::path::PathBuf> {
    std::env::current_exe()
        .ok()
        .filter(|p| p.file_stem().is_some_and(|s| s == "ekphrasis"))
}
