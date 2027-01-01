use super::{BgMode, Command, Engine, Out};
use crate::app::App;
use lumo_core::jobs::{JobRef, JobStatus};
use lumo_core::{Error, Result};
use lumo_masks::operations::{self, BackgroundSpec, EraseSpec};
use lumo_masks::runtime::OrtSegmenter;
use std::sync::Arc;

pub async fn run(app: &App, out: &Out, command: Command) -> Result<()> {
    let model = Arc::new(OrtSegmenter::new(app.root.clone()));
    let (pid, job) = match command {
        Command::Erase {
            id,
            mask,
            engine,
            hint,
            from,
        } => {
            let size = operations::source_size(&app.jobs, &id, from)?;
            let mask = lumo_masks::editing::read_mask(&std::fs::read(mask)?, size)?;
            let engine = match engine {
                Engine::Lama => "lama",
                Engine::Codex => "codex",
                Engine::Provider => "provider",
            }
            .into();
            let job = operations::start_erase(
                &app.jobs,
                model,
                Arc::clone(&app.runner),
                &id,
                EraseSpec {
                    base: from,
                    mask,
                    keep: None,
                    engine,
                    hint,
                    people: 0,
                },
            )?;
            (id, job)
        }
        Command::Background {
            id,
            mode,
            color,
            blur,
            from,
        } => {
            let mode = match mode {
                BgMode::Transparent => "transparent",
                BgMode::Color => "color",
                BgMode::Blur => "blur",
            }
            .into();
            let job = operations::start_background(
                &app.jobs,
                model,
                &id,
                BackgroundSpec {
                    base: from,
                    mode,
                    color,
                    blur,
                },
            )?;
            (id, job)
        }
        _ => return Err(Error::BadInput("not a mask command".into())),
    };
    wait(app, out, &pid, job).await
}

async fn wait(app: &App, out: &Out, pid: &str, job: JobRef) -> Result<()> {
    let (mut printed, mut interrupted) = (0, false);
    loop {
        let snapshot = job.lock().unwrap().clone();
        for line in &snapshot.log[printed..] {
            eprintln!("{line}");
        }
        printed = snapshot.log.len();
        if interrupted && snapshot.status != JobStatus::Running {
            return Err(Error::Cancelled("Отменено".into()));
        }
        match snapshot.status {
            JobStatus::Done => {
                let meta = app.root.load_meta(pid)?;
                out.print(
                    || format!("{} v{}: {}", pid, meta.current, snapshot.message),
                    || serde_json::json!(meta),
                );
                return Ok(());
            }
            JobStatus::Error => {
                return Err(if snapshot.message == lumo_core::error::BUSY_MESSAGE {
                    Error::Busy
                } else {
                    Error::Image(snapshot.message)
                })
            }
            JobStatus::Running => {}
        }
        tokio::select! {
            _=tokio::time::sleep(std::time::Duration::from_millis(30))=>{},
            result=tokio::signal::ctrl_c(),if !interrupted=>{
                result?;interrupted=true;app.jobs.cancel(pid);
            }
        }
    }
}
