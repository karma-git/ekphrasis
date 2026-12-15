//! Interactive CLI edit: stderr progress, stdout result, SIGINT cancellation.

use std::sync::Arc;
use std::time::Instant;

use ek_codex::runner::{edit_prompt, Log, Request, Role, Task};
use ek_core::store::{branch_history, current_version, next_version_n, version, NewVersion};
use ek_core::{Error, Result};
use tokio_util::sync::CancellationToken;

use super::Out;
use crate::app::App;

pub async fn run(
    app: &App,
    out: &Out,
    pid: &str,
    prompt: &str,
    from: Option<u32>,
    model: Option<String>,
) -> Result<()> {
    if prompt.trim().is_empty() {
        return Err(Error::BadInput("empty edit request".into()));
    }
    let _guard = app.jobs.locks().try_lock(&app.root, pid)?;
    let started = Instant::now();
    let meta = app.root.load_meta(pid)?;
    let base = match from {
        Some(n) => version(&meta, n)?,
        None => current_version(&meta)?,
    };
    let history = branch_history(&meta, base.n)?;
    let n = next_version_n(&meta);
    let name = format!("v{n}.png");
    let dir = app.root.photo_dir(pid)?;
    let path = dir.join(&name);
    if path.symlink_metadata().is_ok() {
        return Err(Error::BadInput("output already exists".into()));
    }
    let input = app.root.version_input(pid, &base.file)?;
    let scratch = ekphrasis::service::recipe_timestamp(&dir);
    let mut request = Request::new(
        &dir,
        edit_prompt(
            input.file(),
            &name,
            prompt,
            &history,
            crate::app::renderer().as_deref(),
        ),
        vec![input.path().to_owned()],
    )
    .task(Task::Edit {
        instruction: prompt.trim().into(),
        output: name.clone(),
    });
    request.model = model;
    let log: Log = Arc::new(|line| eprintln!("{line}"));
    let cancel = CancellationToken::new();
    let interrupt = cancel.clone();
    let listener = tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            interrupt.cancel();
        }
    });
    let result = async {
        let run = app
            .runner
            .run(request, cancel.clone(), Some(Arc::clone(&log)))
            .await?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled("Отменено".into()));
        }
        let extra = ekphrasis::service::edit_metadata(&dir, &name, scratch, run.recipe.as_ref());
        app.runner
            .finish(Role::Edit, &run, &dir, &name, Some(&log))?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled("Отменено".into()));
        }
        app.root.add_version(
            pid,
            NewVersion {
                n,
                file: name,
                parent: base.n,
                prompt: prompt.trim().into(),
                reply: if run.last_message.is_empty() {
                    "Done".into()
                } else {
                    run.last_message
                },
                seconds: started.elapsed().as_secs_f64().round_ties_even() as u64,
                extra,
            },
        )
    }
    .await;
    listener.abort();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    let result = result?;
    out.print(
        || format!("{} v{}: {}", pid, n, result.versions.last().unwrap().reply),
        || serde_json::json!(result),
    );
    Ok(())
}
