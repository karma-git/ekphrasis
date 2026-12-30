//! Cancellable Codex subprocesses; tests use a local executable instead of a service.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use lumo_core::{Error, Result};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::prompts;

pub type Log = Arc<dyn Fn(&str) + Send + Sync>;
pub type RunFuture<'a> = Pin<Box<dyn Future<Output = Result<CodexRun>> + Send + 'a>>;

/// Typed work for direct providers. The existing Codex prompt stays private to
/// the CLI adapter (it can contain local paths and shell instructions).
#[derive(Debug, Clone)]
pub enum Task {
    Edit { instruction: String, output: String },
    Compile { brief: String },
    Generate { instruction: String, output: String },
    Inpaint { instruction: String },
    Qa,
    Caption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Vision,
    Image,
    Edit,
}

impl Task {
    pub fn role(&self) -> Role {
        match self {
            Self::Edit { .. } => Role::Edit,
            Self::Generate { .. } | Self::Inpaint { .. } => Role::Image,
            _ => Role::Vision,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub task: Option<Task>,
    pub workdir: PathBuf,
    pub prompt: String,
    pub images: Vec<PathBuf>,
    pub model: Option<String>,
    pub sandbox: String,
}

impl Request {
    pub fn new(workdir: &Path, prompt: String, images: Vec<PathBuf>) -> Self {
        Self {
            task: None,
            workdir: workdir.to_owned(),
            prompt,
            images,
            model: None,
            sandbox: "workspace-write".into(),
        }
    }

    pub fn task(mut self, task: Task) -> Self {
        self.task = Some(task);
        self
    }
}

#[derive(Debug, Clone)]
pub struct Run {
    pub recipe: Option<Value>,
    pub thread_id: Option<String>,
    pub last_message: String,
    pub returncode: Option<i32>,
    pub started: SystemTime,
    pub log: Vec<String>,
}

pub type CodexRun = Run;

pub trait Runner: Send + Sync {
    fn is_codex(&self, _role: Role) -> bool {
        true
    }

    fn validate(&self, _role: Role) -> Result<()> {
        Ok(())
    }

    /// Identify custom routes when hashing a batch for later review or resume.
    /// Exclude credentials. The legacy Codex route keeps existing digests valid.
    fn batch_route(&self, _role: Role) -> Result<Option<String>> {
        Ok(None)
    }

    fn finish(
        &self,
        role: Role,
        run: &CodexRun,
        dir: &Path,
        out: &str,
        log: Option<&Log>,
    ) -> Result<PathBuf> {
        if self.is_codex(role) {
            finish_edit(run, dir, out, generated_dir().as_deref(), log)
        } else {
            // A direct provider writes the requested PNG. Never scan Codex's
            // global image cache for an unrelated artifact or remove its files.
            let path = dir.join(out);
            if run.returncode != Some(0) || !path.symlink_metadata()?.is_file() {
                return Err(Error::Provider("Provider did not produce an image".into()));
            }
            image::open(&path).map_err(|e| Error::Image(e.to_string()))?;
            Ok(path)
        }
    }

    fn run<'a>(
        &'a self,
        request: Request,
        cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a>;
}

/// Backwards-compatible name for existing injected runners.
pub use Runner as CodexRunner;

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
                .env_remove("ANTHROPIC_API_KEY")
                .env_remove("GEMINI_API_KEY")
                .env_remove("LUMO_COMPATIBLE_API_KEY")
                .env_remove("EKPHRASIS_COMPATIBLE_API_KEY")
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
                recipe: None,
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

/// The executable is one shell argument, even after moving the app to a
/// directory with spaces, quotes or shell metacharacters.
pub fn renderer_arg(path: &Path) -> String {
    shlex::try_quote(&path.to_string_lossy())
        .expect("executable paths cannot contain NUL")
        .into_owned()
}

fn edit_history(history: &[String]) -> String {
    if history.is_empty() {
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
    }
}

/// Explicit image edits must also use generation when the selected provider is Codex.
pub fn generate_prompt(src: &str, out: &str, request: &str, history: &[String]) -> String {
    format!(
        "Use the built-in image generation tool to edit the attached photo `{src}`.\n\n\
         User request:\n{}\n\n\
         Produce exactly ONE edited image and save it as `{out}` in the current directory. \
         Leave existing files unchanged. Do not write code or recipes. \
         Finish with one short sentence in the language of the request.\n{}",
        request.trim(),
        edit_history(history),
    )
}

pub fn edit_prompt(
    src: &str,
    out: &str,
    request: &str,
    history: &[String],
    renderer: Option<&Path>,
) -> String {
    let history = edit_history(history);
    let bin = renderer.map_or_else(|| "unavailable".into(), renderer_arg);
    let ops = edit_ops();
    let mut prompt = format_prompt(
        prompts::EDIT_TEMPLATE,
        &[
            ("src", src),
            ("out", out),
            ("request", request.trim()),
            ("renderer", &bin),
            ("ops", &ops),
            ("history", &history),
        ],
    );
    if renderer.is_none() {
        prompt.push_str(NO_RENDERER);
    }
    prompt
}

/// Appended when there is no `lumo` binary to render recipes with.
pub const NO_RENDERER: &str = "\nThe recipe renderer is unavailable. Do NOT write code or recipes. Use only the built-in image generation tool.\n";

/// Ops a one-off edit recipe may use: the style ops plus photo-specific crop and straighten.
pub fn edit_ops() -> String {
    format!("{}\n{}", prompts::RECIPE_OPS, prompts::EDIT_ONLY_OPS)
}

/// Scratch recipe Codex writes next to the photo for precise edits; removed after the run.
pub const EDIT_RECIPE: &str = "_recipe.json";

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
    let _ = std::fs::remove_file(workdir.join(EDIT_RECIPE));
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
