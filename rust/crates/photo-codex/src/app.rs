//! State shared by the web UI, the CLI and the MCP server.

use std::sync::Arc;

use pc_core::jobs::JobRegistry;
use pc_core::locks::PhotoLocks;
use pc_core::store::Root;

#[derive(Clone)]
pub struct App {
    pub root: Root,
    pub jobs: Arc<JobRegistry>,
    pub styles: Arc<pc_styles::service::Styles>,
    pub batches: Arc<pc_styles::batches::Batches>,
    pub runner: Arc<dyn pc_codex::runner::CodexRunner>,
    pub segmenter: Arc<dyn pc_masks::runtime::Segmenter>,
}

impl App {
    pub fn start_edit(
        &self,
        pid: &str,
        prompt: &str,
        base: Option<u32>,
    ) -> pc_core::Result<pc_core::jobs::JobRef> {
        use pc_codex::runner::{edit_prompt, finish_edit, generated_dir, Log, Request};
        use pc_core::{store::branch_history, Error};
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
                let python = pc_codex::python::detect(root.base());
                let history = branch_history(meta, base.n)?;
                let request = Request::new(
                    &dir,
                    edit_prompt(&base.file, out, &text, &history, python.as_ref()),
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
                finish_edit(&run, &dir, out, generated_dir().as_deref(), Some(&log))?;
                Ok((
                    if run.last_message.is_empty() {
                        "Done".into()
                    } else {
                        run.last_message
                    },
                    Default::default(),
                ))
            }),
        )
    }

    pub fn new(root: Root) -> pc_core::Result<Self> {
        let python = pc_codex::python::detect(root.base());
        let segmenter = Arc::new(pc_masks::runtime::OrtSegmenter::new(root.clone()));
        Self::with_dependencies(
            root,
            Arc::new(pc_codex::runner::ProcessRunner::default()),
            segmenter,
            python,
        )
    }

    pub fn with_dependencies(
        root: Root,
        runner: Arc<dyn pc_codex::runner::CodexRunner>,
        segmenter: Arc<dyn pc_masks::runtime::Segmenter>,
        python: Option<pc_codex::python::Python>,
    ) -> pc_core::Result<Self> {
        root.ensure_dirs()?;
        let jobs = JobRegistry::new(root.clone(), PhotoLocks::new());
        let mut styles = pc_styles::service::Styles::new(root.clone(), Arc::clone(&runner), python);
        Arc::get_mut(&mut styles)
            .expect("new style service")
            .photo_locks = Arc::clone(jobs.locks());
        // Codex tests style recipes with `photo-codex style-render`; only offer a real binary.
        Arc::get_mut(&mut styles)
            .expect("new style service")
            .renderer = std::env::current_exe()
            .ok()
            .filter(|p| p.file_stem().is_some_and(|s| s == "photo-codex"));
        let batches = pc_styles::batches::Batches::new(Arc::clone(&styles));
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
