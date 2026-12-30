use crate::service::{Settings, Styles};
use lumo_codex::prompts::{JUDGE_TEMPLATE, STYLE_APPLY_TEMPLATE};
use lumo_codex::runner::{
    edit_ops, format_prompt, renderer_arg, Log, Request, Role, Task, NO_RENDERER,
};
use lumo_core::meta::{Extra, StyleMeta};
use lumo_core::store::{next_version_n, version, NewVersion};
use lumo_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub file: String,
    pub reply: String,
    pub score: Option<u8>,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_dist: Option<[f32; 2]>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchItem {
    pub sample: bool,
    pub base: u32,
    pub previous: u32,
    pub pid: String,
    pub name: String,
    pub base_file: String,
    pub status: String,
    pub n: Option<u32>,
    pub message: String,
    pub seconds: Option<u64>,
    pub log: Vec<String>,
    pub score: Option<u8>,
    pub attempts: Vec<Attempt>,
    pub phase: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Batch {
    pub state: State,
    pub testing: bool,
    pub queue_error: Option<String>,
    style_digest: [u8; 32],
    pub id: String,
    pub style_id: String,
    pub style_name: String,
    pub from_original: bool,
    pub items: Vec<BatchItem>,
    pub created: f64,
    pub done: bool,
}
mod queue;
mod samples;
pub use queue::{Action, State};
pub type BatchRef = Arc<Mutex<Batch>>;
type Entry = (BatchRef, CancellationToken);
struct PendingOutput {
    path: std::path::PathBuf,
    committed: bool,
}
impl PendingOutput {
    fn new(path: std::path::PathBuf) -> Self {
        Self {
            path,
            committed: false,
        }
    }
}
impl Drop for PendingOutput {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
struct Generated {
    reply: String,
    attempts: Vec<Attempt>,
    best: Attempt,
    outputs: Vec<PendingOutput>,
}
pub struct Batches {
    pub styles: Arc<Styles>,
    items: Mutex<HashMap<String, Entry>>,
}

impl Batches {
    async fn apply_item(
        self: &Arc<Self>,
        batch: BatchRef,
        index: usize,
        style: &StyleMeta,
        cancel: CancellationToken,
    ) {
        let (pid, bid, base_n, previous) = {
            let b = batch.lock().unwrap();
            let item = &b.items[index];
            (item.pid.clone(), b.id.clone(), item.base, item.previous)
        };
        let started = Instant::now();
        let result = async {
            let _guard = loop {
                if cancel.is_cancelled() || batch.lock().unwrap().state == State::Pausing {
                    return Err(Error::Cancelled("Отменено".into()));
                }
                match self.styles.photo_locks.try_lock(&self.styles.root, &pid) {
                    Ok(guard) => break guard,
                    Err(Error::Busy) => tokio::time::sleep(Duration::from_millis(30)).await,
                    Err(e) => return Err(e),
                }
            };
            let meta = self.styles.root.load_meta(&pid)?;
            // The process may have exited after committing a photo but before
            // checkpointing its result. Do not spend quota or append it twice.
            if let Some(v) = meta
                .versions
                .iter()
                .find(|v| v.extra.get("batch_id").and_then(Value::as_str) == Some(&bid))
            {
                return Ok((v.n, v.reply.clone()));
            }
            if meta.current != previous {
                return Err(Error::BadInput(
                    "photo changed since batch selection".into(),
                ));
            }
            let base = version(&meta, base_n)?;
            let dir = self.styles.root.photo_dir(&pid)?;
            // Interrupted renders can leave an orphan. Neither overwrite it nor
            // let it permanently block this photo from resuming.
            let mut n = next_version_n(&meta);
            while dir.join(format!("v{n}.png")).symlink_metadata().is_ok()
                || (1..=4).any(|a| {
                    dir.join(format!("v{n}_a{a}.png"))
                        .symlink_metadata()
                        .is_ok()
                })
            {
                n += 1;
            }
            let name = format!("v{n}.png");
            let path = dir.join(&name);
            let mut output = PendingOutput::new(path.clone());
            let mut attempt_outputs = Vec::new();
            let mut extra = Extra::new();
            extra.insert("batch_id".into(), json!(bid));
            extra.insert("style".into(), json!(style.id));
            extra.insert("mode".into(), json!(style.kind));
            let reply = match style.kind.as_deref() {
                Some("script") => {
                    let _slot = self
                        .styles
                        .local_slots
                        .acquire()
                        .await
                        .map_err(|e| Error::Image(e.to_string()))?;
                    let input = self.styles.root.version_input(&pid, &base.file)?;
                    let recipe = self
                        .styles
                        .run_script(&style.id, input.path(), &path, cancel.clone())
                        .await?;
                    extra.insert("recipe".into(), recipe);
                    "Стиль применён рецептом".into()
                }
                Some("lut") => {
                    let _slot = self
                        .styles
                        .local_slots
                        .acquire()
                        .await
                        .map_err(|e| Error::Image(e.to_string()))?;
                    let cube = self.styles.root.style_dir(&style.id)?.join("style.cube");
                    let root = self.styles.root.clone();
                    let source = (pid.clone(), base.file.clone());
                    let dst = path.clone();
                    tokio::task::spawn_blocking(move || {
                        let lut = lumo_imaging::color::read_cube(&cube)?;
                        let image = root.version_image(&source.0, &source.1)?;
                        lumo_imaging::color::apply_lut(&image, &lut)
                            .save_with_format(dst, image::ImageFormat::Png)
                            .map_err(|e| Error::Image(e.to_string()))
                    })
                    .await
                    .map_err(|e| Error::Image(e.to_string()))??;
                    "Стиль применён LUT-таблицей".into()
                }
                Some("generative") => {
                    let input = self.styles.root.version_input(&pid, &base.file)?;
                    let generated = self
                        .generate(&batch, index, style, input.file(), n, cancel.clone())
                        .await?;
                    std::fs::copy(dir.join(&generated.best.file), &path)?;
                    extra.insert("attempts".into(), json!(generated.attempts));
                    extra.insert("score".into(), json!(generated.best.score));
                    attempt_outputs = generated.outputs;
                    generated.reply
                }
                _ => return Err(Error::BadInput("unknown style mode".into())),
            };
            if cancel.is_cancelled() {
                return Err(Error::Cancelled("Отменено".into()));
            }
            image::open(&path).map_err(|e| Error::Image(e.to_string()))?;
            self.styles.root.add_version(
                &pid,
                NewVersion {
                    n,
                    file: name,
                    parent: base.n,
                    prompt: format!("Стиль «{}»", style.name),
                    reply: reply.clone(),
                    seconds: started.elapsed().as_secs_f64().round_ties_even() as u64,
                    extra,
                },
            )?;
            output.committed = true;
            for attempt in &mut attempt_outputs {
                attempt.committed = true;
            }
            Ok((n, reply))
        }
        .await;
        let mut b = batch.lock().unwrap();
        let pausing = b.state == State::Pausing;
        let item = &mut b.items[index];
        item.phase.clear();
        item.seconds = Some(started.elapsed().as_secs_f64().round_ties_even() as u64);
        match result {
            Ok((n, reply)) => {
                item.status = "done".into();
                item.n = Some(n);
                item.message = reply;
            }
            Err(Error::Cancelled(_)) if pausing => item.status = "queued".into(),
            Err(e) => {
                item.status = "error".into();
                item.message = e.to_string();
            }
        }
        self.checkpoint(&mut b);
        drop(b);
        self.styles.bump();
    }

    async fn generate(
        &self,
        batch: &BatchRef,
        index: usize,
        style: &StyleMeta,
        source: &str,
        n: u32,
        cancel: CancellationToken,
    ) -> Result<Generated> {
        let settings = Settings::from_style(style).normalized();
        self.styles.runner.validate(Role::Image)?;
        if settings.qa {
            self.styles.runner.validate(Role::Vision)?;
        }
        let sid = &style.id;
        let sdir = self.styles.root.style_dir(sid)?;
        let pid = batch.lock().unwrap().items[index].pid.clone();
        let dir = self.styles.root.photo_dir(&pid)?;
        let refs = match (&style.ref_before, &style.ref_after) {
            (Some(a), Some(b)) => Some((sdir.join(a), sdir.join(b))),
            _ => None,
        };
        let attempts_max = if settings.qa {
            settings.qa_attempts.max(1)
        } else {
            1
        };
        let (mut attempts, mut feedback, mut last_error) =
            (Vec::<Attempt>::new(), String::new(), String::new());
        let mut outputs = Vec::new();
        for a in 1..=attempts_max {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled("Отменено".into()));
            }
            let name = format!("v{n}_a{a}.png");
            let path = dir.join(&name);
            if path.symlink_metadata().is_ok() {
                last_error = "attempt output already exists".into();
                continue;
            }
            let pending = PendingOutput::new(path.clone());
            batch.lock().unwrap().items[index].phase = format!("генерация {a}/{attempts_max}");
            self.styles.bump();
            let ref_lines = if refs.is_some() {
                "2. REFERENCE BEFORE — an example photo before the style was applied.\n3. REFERENCE AFTER — the same example photo after the style: this is the target look.\n"
            } else {
                ""
            };
            let feedback_block = if feedback.is_empty() {
                String::new()
            } else {
                format!("\nA previous attempt on this photo was REJECTED by the QA reviewer with this feedback — fix exactly these problems:\n{feedback}\n")
            };
            let steps = style
                .steps
                .iter()
                .enumerate()
                .map(|(i, s)| format!("{}. {s}", i + 1))
                .collect::<Vec<_>>()
                .join("\n");
            let renderer = self.styles.renderer.as_deref();
            let bin = renderer.map_or_else(|| "unavailable".into(), renderer_arg);
            let ops = edit_ops();
            let mut prompt = format_prompt(
                STYLE_APPLY_TEMPLATE,
                &[
                    ("src", source),
                    ("out", &name),
                    ("ref_lines", ref_lines),
                    ("brief", &style.brief),
                    ("steps", &steps),
                    ("feedback", &feedback_block),
                    ("renderer", &bin),
                    ("ops", &ops),
                ],
            );
            if renderer.is_none() {
                prompt.push_str(NO_RENDERER);
            }
            let mut images = vec![dir.join(source)];
            if let Some((before, after)) = &refs {
                images.extend([before.clone(), after.clone()]);
            }
            let sink = Arc::clone(batch);
            let changes = self.styles.changes.clone();
            let log: Log = Arc::new(move |line| {
                sink.lock().unwrap().items[index].log.push(line.into());
                lumo_core::jobs::bump(&changes);
            });
            let result = self
                .styles
                .run_ai(
                    Request::new(&dir, prompt, images).task(Task::Generate {
                        instruction: format!(
                            "Edit the first image. {ref_lines}Style: {}\n{steps}\n{feedback_block}",
                            style.brief
                        ),
                        output: name.clone(),
                    }),
                    cancel.clone(),
                    Some(log.clone()),
                )
                .await;
            let run = match result {
                Ok(run) => {
                    match self
                        .styles
                        .runner
                        .finish(Role::Image, &run, &dir, &name, Some(&log))
                    {
                        Ok(_) => run,
                        Err(e) if !self.styles.runner.is_codex(Role::Image) => return Err(e),
                        Err(e) => {
                            last_error = e.to_string();
                            let _ = std::fs::remove_file(&path);
                            continue;
                        }
                    }
                }
                Err(Error::Cancelled(message)) => return Err(Error::Cancelled(message)),
                // QA attempts are for rejected images. Resending a failed
                // request could charge twice if the API already processed it.
                Err(e) if !self.styles.runner.is_codex(Role::Image) => return Err(e),
                Err(e) => {
                    last_error = e.to_string();
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
            };
            let mut attempt = Attempt {
                file: name.clone(),
                reply: run.last_message,
                score: None,
                reason: String::new(),
                color_dist: None,
            };
            if settings.harmonize && settings.harmonize_strength > 0.0 {
                if let Some((_, reference)) = &refs {
                    batch.lock().unwrap().items[index].phase = "гармонизация цвета".into();
                    self.styles.bump();
                    let im = image::open(&path).map_err(|e| Error::Image(e.to_string()))?;
                    let reference =
                        image::open(reference).map_err(|e| Error::Image(e.to_string()))?;
                    let (out, before, after) = lumo_imaging::color::harmonize(
                        &im,
                        &reference,
                        settings.harmonize_strength as f32,
                    );
                    out.save_with_format(&path, image::ImageFormat::Png)
                        .map_err(|e| Error::Image(e.to_string()))?;
                    attempt.color_dist = Some([before, after]);
                    log(&format!(
                        "🎚 цвет подтянут к эталону: расстояние {before} → {after}"
                    ));
                }
            }
            if settings.qa {
                batch.lock().unwrap().items[index].phase = format!("проверка {a}/{attempts_max}");
                self.styles.bump();
                let ref_lines = if refs.is_some() {
                    "3. REFERENCE BEFORE — an example photo before the style.\n4. REFERENCE AFTER — the example after the style: the target look.\n"
                } else {
                    ""
                };
                let prompt = format_prompt(
                    JUDGE_TEMPLATE,
                    &[("ref_lines", ref_lines), ("brief", &style.brief)],
                );
                let mut images = vec![dir.join(source), path.clone()];
                if let Some((before, after)) = &refs {
                    images.extend([before.clone(), after.clone()]);
                }
                let mut request = Request::new(&dir, prompt, images).task(Task::Qa);
                request.sandbox = "read-only".into();
                match self.styles.run_ai(request, cancel.clone(), None).await {
                    Ok(run) => {
                        let (score, reason) = judge_reply(&run.last_message);
                        attempt.score = score;
                        attempt.reason = reason;
                    }
                    Err(Error::Cancelled(message)) => return Err(Error::Cancelled(message)),
                    Err(e) if !self.styles.runner.is_codex(Role::Vision) => return Err(e),
                    Err(e) => attempt.reason = e.to_string(),
                }
                log(&format!(
                    "🧐 оценка {}/10: {}",
                    attempt.score.map_or("?".into(), |s| s.to_string()),
                    attempt.reason
                ));
            }
            feedback = attempt.reason.clone();
            let accepted = !settings.qa || attempt.score.unwrap_or(0) >= settings.qa_threshold;
            attempts.push(attempt);
            outputs.push(pending);
            batch.lock().unwrap().items[index].attempts = attempts.clone();
            self.styles.bump();
            if accepted {
                break;
            }
        }
        let best = attempts
            .iter()
            .reduce(|a, b| {
                if b.score.unwrap_or(0) > a.score.unwrap_or(0) {
                    b
                } else {
                    a
                }
            })
            .cloned()
            .ok_or(Error::Codex(last_error))?;
        batch.lock().unwrap().items[index].score = best.score;
        self.styles.bump();
        let mut reply = best.reply.clone();
        if let Some(score) = best.score {
            reply.push_str(&format!(" · QA {score}/10"));
            if score < settings.qa_threshold {
                reply.push_str(&format!(
                    " (ниже порога {}, взят лучший из {})",
                    settings.qa_threshold,
                    attempts.len()
                ));
            }
        }
        Ok(Generated {
            reply,
            attempts,
            best,
            outputs,
        })
    }
}

pub fn judge_reply(text: &str) -> (Option<u8>, String) {
    let value = text
        .find('{')
        .zip(text.rfind('}'))
        .and_then(|(a, b)| text.get(a..=b))
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    if let Some(value) = value {
        let score = value["score"]
            .as_f64()
            .or_else(|| value["score"].as_str().and_then(|s| s.parse().ok()))
            .filter(|s| s.is_finite())
            .map(|s| s.clamp(1.0, 10.0) as u8);
        return (score, value["reason"].as_str().unwrap_or("").trim().into());
    }
    (
        None,
        if text.is_empty() {
            "судья не ответил".into()
        } else {
            text.into()
        },
    )
}
