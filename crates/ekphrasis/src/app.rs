//! State shared by the web UI, the CLI and the MCP server.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::providers::{Config, ProviderRunner};
use ek_codex::runner::Role;
use ek_core::jobs::JobRegistry;
use ek_core::locks::PhotoLocks;
use ek_core::store::Root;

/// Ordinary prompts follow the edit setting. Generative presets use the image provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMode {
    Prompt,
    Generate,
}

impl EditMode {
    pub fn role(self) -> Role {
        match self {
            Self::Prompt => Role::Edit,
            Self::Generate => Role::Image,
        }
    }
}

#[derive(Clone)]
pub struct App {
    pub root: Root,
    pub providers: Config,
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
        self.start_edit_with_mode(pid, prompt, base, EditMode::Prompt)
    }

    pub fn start_edit_with_mode(
        &self,
        pid: &str,
        prompt: &str,
        base: Option<u32>,
        mode: EditMode,
    ) -> ek_core::Result<ek_core::jobs::JobRef> {
        use ek_codex::runner::{edit_prompt, generate_prompt, Log, Request, Task};
        use ek_core::{store::branch_history, Error};
        use tokio_util::sync::CancellationToken;
        if prompt.trim().is_empty() {
            return Err(Error::BadInput("empty prompt".into()));
        }
        if self.jobs.photo_busy(pid) {
            return Err(Error::Busy);
        }
        self.runner.validate(mode.role())?;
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
                let input = root.version_input(&meta.id, &base.file)?;
                let scratch = crate::service::recipe_timestamp(&dir);
                let (prompt, task) = match mode {
                    EditMode::Prompt => (
                        edit_prompt(input.file(), out, &text, &history, renderer().as_deref()),
                        Task::Edit {
                            instruction: text,
                            output: out.into(),
                        },
                    ),
                    EditMode::Generate => (
                        generate_prompt(input.file(), out, &text, &history),
                        Task::Generate {
                            instruction: text,
                            output: out.into(),
                        },
                    ),
                };
                let request = Request::new(&dir, prompt, vec![input.path().to_owned()]).task(task);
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
                let extra = crate::service::edit_metadata(&dir, out, scratch, run.recipe.as_ref());
                runner.finish(mode.role(), &run, &dir, out, Some(&log))?;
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
        Self::with_providers(root, Config::from_env())
    }

    pub fn with_providers(root: Root, providers: Config) -> ek_core::Result<Self> {
        let segmenter: Arc<dyn ek_masks::runtime::Segmenter> =
            Arc::new(ek_masks::runtime::OrtSegmenter::new(root.clone()));
        let mut app = Self::with_dependencies(
            root,
            Arc::new(ProviderRunner::new(providers, segmenter.clone())),
            segmenter,
        )?;
        app.providers = providers;
        Ok(app)
    }

    pub fn with_dependencies(
        root: Root,
        runner: Arc<dyn ek_codex::runner::CodexRunner>,
        segmenter: Arc<dyn ek_masks::runtime::Segmenter>,
    ) -> ek_core::Result<Self> {
        root.ensure_dirs()?;
        let jobs = JobRegistry::new(root.clone(), PhotoLocks::new());
        let mut styles = ek_styles::service::Styles::new(root.clone(), Arc::clone(&runner));
        let service = Arc::get_mut(&mut styles).expect("new style service");
        service.photo_locks = Arc::clone(jobs.locks());
        service.renderer = renderer();
        let engine = Arc::clone(&segmenter);
        service.resolve_mask = Arc::new(move |source, image| {
            ek_masks::segment::recipe_mask(engine.as_ref(), source, image)
        });
        let batches = ek_styles::batches::Batches::new(Arc::clone(&styles));
        Ok(Self {
            root,
            providers: Config::default(),
            jobs,
            styles,
            batches,
            runner,
            segmenter,
        })
    }
}

/// The `ekphrasis` binary Codex calls to render recipes (`style-render`).
pub fn renderer() -> Option<PathBuf> {
    renderer_for(&std::env::current_exe().ok()?)
}

fn renderer_for(exe: &Path) -> Option<PathBuf> {
    // Only the GUI may look for a sibling. Cargo test harnesses must never
    // pick up a nearby CLI, and moving the app must not require changing PATH.
    match exe.file_name()?.to_str()? {
        "ekphrasis" => Some(exe.to_owned()),
        "ekphrasis.exe" if cfg!(windows) => Some(exe.to_owned()),
        "ekphrasis-mac" | "ekphrasis-gui" if exe.is_absolute() => {
            which::which(exe.with_file_name("ekphrasis")).ok()
        }
        _ => None,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn renderer_is_the_cli_or_the_gui_executable_sibling_only() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("Photo Apps/Ekphrasis.app/Contents/MacOS");
        fs::create_dir_all(&bin).unwrap();
        let gui = bin.join("ekphrasis-mac");
        let cli = bin.join("ekphrasis");
        assert_eq!(renderer_for(&gui), None);
        fs::write(&cli, b"").unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(renderer_for(&gui), None);
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(renderer_for(&cli), Some(cli.clone()));
        assert_eq!(renderer_for(&gui), Some(cli.clone()));
        assert_eq!(renderer_for(&bin.join("ekphrasis-gui")), Some(cli));
        assert_eq!(renderer_for(&bin.join("ekphrasis-abc123")), None);
        assert_eq!(renderer_for(&bin.join("ekphrasis_mac-abc123")), None);
        assert_eq!(renderer(), None, "running inside a Cargo test harness");
    }
}
