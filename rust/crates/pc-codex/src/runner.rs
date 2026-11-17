//! Cancellable Codex subprocesses; tests use a local executable instead of a service.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use pc_core::{Error, Result};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::{prompts, python::Python};

pub type Log = Arc<dyn Fn(&str) + Send + Sync>;
pub type RunFuture<'a> = Pin<Box<dyn Future<Output = Result<CodexRun>> + Send + 'a>>;

#[derive(Debug, Clone)]
pub struct Request {
    pub workdir: PathBuf,
    pub prompt: String,
    pub images: Vec<PathBuf>,
    pub model: Option<String>,
    pub sandbox: String,
}

impl Request {
    pub fn new(workdir: &Path, prompt: String, images: Vec<PathBuf>) -> Self {
        Self {
            workdir: workdir.to_owned(),
            prompt,
            images,
            model: None,
            sandbox: "workspace-write".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CodexRun {
    pub thread_id: Option<String>,
    pub last_message: String,
    pub returncode: Option<i32>,
    pub started: SystemTime,
    pub log: Vec<String>,
}

pub trait CodexRunner: Send + Sync {
    fn run<'a>(
        &'a self,
        request: Request,
        cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a>;
}

#[derive(Clone)]
pub struct ProcessRunner {
    pub executable: PathBuf,
    pub timeout: Duration,
}

impl Default for ProcessRunner {
    fn default() -> Self {
        Self {
            executable: PathBuf::from("codex"),
            timeout: Duration::from_secs(900),
        }
    }
}

fn short(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= limit {
        text
    } else {
        text.chars()
            .take(limit.saturating_sub(1))
            .chain(['…'])
            .collect()
    }
}

pub fn describe_event(event: &Value) -> Option<String> {
    let kind = event["type"].as_str().unwrap_or("");
    let item = &event["item"];
    let item_kind = item["type"].as_str().unwrap_or("");
    let text = item["text"].as_str().unwrap_or("");
    match (kind, item_kind) {
        ("thread.started", _) => Some("Codex session started".into()),
        ("item.started", "command_execution") => Some(format!(
            "⚙ {}",
            short(item["command"].as_str().unwrap_or(""), 160)
        )),
        ("item.completed", "agent_message") => Some(format!("💬 {}", text.trim())),
        ("item.completed", "reasoning") => Some(format!("🧠 {}", short(text, 160))),
        ("item.completed", "command_execution") => {
            if item["exit_code"] == 0 {
                None
            } else {
                Some(format!("⚠ command exited with {}", item["exit_code"]))
            }
        }
        ("item.completed", k) if k.contains("image") => Some("🎨 image generated".into()),
        ("item.completed", k) if !k.is_empty() && k != "todo_list" => Some(format!("• {k}")),
        ("turn.completed", _) => {
            let usage = &event["usage"];
            let n = |k: &str| usage[k].as_u64().map_or("?".into(), |n| n.to_string());
            Some(format!(
                "✓ done ({} in / {} out tokens)",
                n("input_tokens"),
                n("output_tokens")
            ))
        }
        ("turn.failed" | "error", _) => {
            let value = event
                .get("error")
                .or_else(|| event.get("message"))
                .unwrap_or(event);
            Some(format!(
                "✖ {}",
                short(value.as_str().unwrap_or(&value.to_string()), 400)
            ))
        }
        _ => None,
    }
}

fn consume(raw: &str, run: &mut CodexRun, on_log: &Option<Log>) {
    let raw = raw.trim();
    if raw.is_empty() {
        return;
    }
    let line = match serde_json::from_str::<Value>(raw) {
        Ok(event) => {
            if event["type"] == "thread.started" {
                run.thread_id = event["thread_id"].as_str().map(str::to_owned);
            }
            if event["type"] == "item.completed" && event["item"]["type"] == "agent_message" {
                run.last_message = event["item"]["text"].as_str().unwrap_or("").trim().into();
            }
            describe_event(&event)
        }
        Err(_) => {
            if raw.starts_with("Reading") {
                None
            } else {
                Some(short(raw, 300))
            }
        }
    };
    if let Some(line) = line {
        emit(run, on_log, line);
    }
}

fn emit(run: &mut CodexRun, log: &Option<Log>, line: String) {
    if let Some(log) = log {
        log(&line);
    }
    run.log.push(line);
}

fn isolate(command: &mut Command) {
    command.kill_on_drop(true);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.as_std_mut().process_group(0);
    }
}

async fn terminate(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(id) = child.id() {
        // Every descendant shares the isolated process group.
        unsafe {
            libc::kill(-(id as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

impl CodexRunner for ProcessRunner {
    fn run<'a>(
        &'a self,
        req: Request,
        cancel: CancellationToken,
        on_log: Option<Log>,
    ) -> RunFuture<'a> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled("Отменено".into()));
            }
            let mut command = Command::new(&self.executable);
            command
                .args([
                    "exec",
                    "--json",
                    "--skip-git-repo-check",
                    "--ephemeral",
                    "-s",
                    &req.sandbox,
                    "-C",
                ])
                .arg(&req.workdir)
                .current_dir(&req.workdir)
                .env_remove("OPENAI_API_KEY")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(model) = &req.model {
                command.args(["-m", model]);
            }
            command.arg("-");
            if !req.images.is_empty() {
                command.arg("-i").args(&req.images);
            }
            isolate(&mut command);
            let started = SystemTime::now();
            let mut child = command.spawn().map_err(|e| {
                Error::Codex(if e.kind() == std::io::ErrorKind::NotFound {
                    "codex CLI not found on PATH".into()
                } else {
                    e.to_string()
                })
            })?;
            let mut stdin = child.stdin.take().expect("piped stdin");
            let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
            let mut stderr = BufReader::new(child.stderr.take().expect("piped stderr")).lines();
            let mut run = CodexRun {
                thread_id: None,
                last_message: String::new(),
                returncode: None,
                started,
                log: Vec::new(),
            };
            emit(&mut run, &on_log, "Sent request to Codex…".into());
            let io = async {
                let write = async {
                    stdin.write_all(req.prompt.as_bytes()).await?;
                    stdin.shutdown().await?;
                    drop(stdin);
                    Ok::<_, std::io::Error>(())
                };
                let read = async {
                    let (mut out_open, mut err_open) = (true, true);
                    while out_open || err_open {
                        tokio::select! {
                            line = stdout.next_line(), if out_open => match line? { Some(line)=>consume(&line,&mut run,&on_log),None=>out_open=false },
                            line = stderr.next_line(), if err_open => match line? { Some(line)=>consume(&line,&mut run,&on_log),None=>err_open=false },
                        }
                    }
                    Ok::<_, std::io::Error>(())
                };
                tokio::try_join!(write, read)?;
                let status = child.wait().await?;
                Ok::<_, std::io::Error>(status)
            };
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(Error::Cancelled("Отменено".into())),
                result = tokio::time::timeout(self.timeout,io) => match result {
                    Ok(Ok(status)) => { run.returncode=status.code(); Ok(run) },
                    Ok(Err(e)) => Err(Error::Codex(e.to_string())),
                    Err(_) => Err(Error::Codex("codex timed out".into())),
                }
            };
            if result.is_err() {
                terminate(&mut child).await;
            }
            result
        })
    }
}

pub fn edit_prompt(
    src: &str,
    out: &str,
    request: &str,
    history: &[String],
    python: Option<&Python>,
) -> String {
    let history = if history.is_empty() {
        String::new()
    } else {
        format!(
            "\nEarlier edits already applied to this photo (for context):\n{}",
            history[history.len().saturating_sub(8)..]
                .iter()
                .map(|s| format!("- {s}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    let interpreter = python
        .filter(|p| p.has_pillow)
        .map(|p| p.path.display().to_string())
        .unwrap_or_else(|| "unavailable".into());
    let mut prompt = format_prompt(
        prompts::EDIT_TEMPLATE,
        &[
            ("src", src),
            ("out", out),
            ("request", request.trim()),
            ("python", &interpreter),
            ("history", &history),
        ],
    );
    if !python.is_some_and(|p| p.has_pillow) {
        prompt.push_str("\nPython with Pillow/numpy is unavailable. Do NOT use Pillow or Python scripts. Use only the built-in image generation tool.\n");
    }
    prompt
}

/// Python-style placeholders, substituted once so user text cannot inject a second placeholder.
pub fn format_prompt(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' {
            if chars.peek() == Some(&'{') {
                chars.next();
                out.push('{');
                continue;
            }
            let mut key = String::new();
            for c in chars.by_ref() {
                if c == '}' {
                    break;
                }
                key.push(c);
            }
            if let Some((_, v)) = values.iter().find(|(k, _)| *k == key) {
                out.push_str(v);
            } else {
                out.push('{');
                out.push_str(&key);
                out.push('}');
            }
        } else if c == '}' && chars.peek() == Some(&'}') {
            chars.next();
            out.push('}');
        } else {
            out.push(c);
        }
    }
    out
}

pub fn generated_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|p| PathBuf::from(p).join(".codex/generated_images"))
}

fn newest_image(
    dir: &Path,
    since: SystemTime,
    depth: usize,
    candidates: &mut Vec<(SystemTime, PathBuf)>,
) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            newest_image(&entry.path(), since, depth - 1, candidates);
        } else if kind.is_file() {
            let path = entry.path();
            if !path.extension().is_some_and(|e| {
                ["png", "jpg", "jpeg", "webp"]
                    .contains(&e.to_string_lossy().to_ascii_lowercase().as_str())
            }) {
                continue;
            }
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                if modified >= since {
                    candidates.push((modified, path));
                }
            }
        }
    }
}

pub fn finish_edit(
    run: &CodexRun,
    workdir: &Path,
    out: &str,
    generated: Option<&Path>,
    log: Option<&Log>,
) -> Result<PathBuf> {
    if run.returncode != Some(0) {
        return Err(Error::Codex(format!(
            "codex exited with code {:?}",
            run.returncode
        )));
    }
    let mut components = Path::new(out).components();
    if !matches!(components.next(), Some(std::path::Component::Normal(_)))
        || components.next().is_some()
    {
        return Err(Error::BadInput("bad output name".into()));
    }
    let path = workdir.join(out);
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(Error::BadInput("output must not be a symbolic link".into()));
    }
    if !path.exists() {
        let mut candidates = Vec::new();
        if let Some(dir) = generated {
            if let Some(id) = run.thread_id.as_deref().filter(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            }) {
                newest_image(&dir.join(id), run.started, 2, &mut candidates);
            }
            if candidates.is_empty() {
                newest_image(dir, run.started, 5, &mut candidates);
            }
        }
        if let Some((_, fallback)) = candidates.into_iter().max_by_key(|(time, _)| *time) {
            if let Some(log) = log {
                log(&format!(
                    "Agent did not save {out}; using generated file {}",
                    fallback.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
            image::open(fallback)
                .and_then(|im| im.save_with_format(&path, image::ImageFormat::Png))
                .map_err(|e| Error::Image(e.to_string()))?;
        }
    }
    image::open(&path).map_err(|e| Error::Image(format!("no valid output image produced: {e}")))?;
    Ok(path)
}

pub async fn run_style_script(
    python: &Python,
    script: &Path,
    src: &Path,
    out: &Path,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<()> {
    if !python.has_pillow {
        return Err(Error::Codex("Python with Pillow/numpy unavailable".into()));
    }
    let script = std::fs::canonicalize(script)?;
    let src = std::fs::canonicalize(src)?;
    let out = std::path::absolute(out)?;
    let mut command = Command::new(&python.path);
    command
        .arg("-I")
        .arg(&script)
        .arg(&src)
        .arg(&out)
        .current_dir(script.parent().expect("script parent"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    isolate(&mut command);
    let mut child = command.spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let io = async {
        use tokio::io::AsyncReadExt;
        let (mut a, mut b) = (Vec::new(), Vec::new());
        tokio::try_join!(stdout.read_to_end(&mut a), stderr.read_to_end(&mut b))?;
        let status = child.wait().await?;
        if !status.success() {
            return Err(Error::Codex(short(
                &String::from_utf8_lossy(if b.is_empty() { &a } else { &b }),
                400,
            )));
        }
        image::open(&out).map_err(|e| Error::Image(e.to_string()))?;
        Ok::<_, Error>(())
    };
    let result = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(Error::Cancelled("Отменено".into())),
        r = tokio::time::timeout(timeout,io) => r.unwrap_or_else(|_|Err(Error::Codex("style.py timed out".into()))),
    };
    if result.is_err() {
        terminate(&mut child).await;
        let _ = std::fs::remove_file(out);
    }
    result
}
