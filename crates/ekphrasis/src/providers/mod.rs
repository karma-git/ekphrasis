//! Route typed tasks without substituting providers on an unavailable capability.
mod http;

use ek_codex::runner::{CodexRun, Log, ProcessRunner, Request, Role, RunFuture, Runner, Task};
use ek_core::{Error, Result};
use ek_masks::runtime::Segmenter;
use image::{DynamicImage, ImageFormat};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Cursor;
use std::path::{Component, Path};
use std::sync::Arc;
use std::time::SystemTime;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    #[default]
    Codex,
    Openai,
    Anthropic,
    Gemini,
    OpenaiCompatible,
    Ollama,
    LmStudio,
    Antigravity,
    Off,
    #[serde(other)]
    Unknown,
}

impl std::fmt::Display for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Codex => "codex",
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenaiCompatible => "openai-compatible",
            Self::Ollama => "ollama",
            Self::LmStudio => "lm-studio",
            Self::Antigravity => "antigravity",
            Self::Off => "off",
            Self::Unknown => "unknown",
        })
    }
}

impl Provider {
    pub const VISION: [Self; 9] = [
        Self::Codex,
        Self::Openai,
        Self::Anthropic,
        Self::Gemini,
        Self::OpenaiCompatible,
        Self::Ollama,
        Self::LmStudio,
        Self::Antigravity,
        Self::Off,
    ];
    pub const IMAGES: [Self; 5] = [
        Self::Codex,
        Self::Openai,
        Self::Gemini,
        Self::Antigravity,
        Self::Off,
    ];

    fn from_env(key: &str) -> Self {
        match std::env::var(key) {
            Ok(name) => serde_json::from_value(Value::String(name)).unwrap_or(Self::Unknown),
            Err(std::env::VarError::NotPresent) => Self::Codex,
            Err(_) => Self::Unknown,
        }
    }
}

/// Safe to persist in GUI settings. Endpoints, models and credentials never enter the library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub vision: Provider,
    pub image: Provider,
    pub image_edits: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Capabilities {
    pub supports_recipes: bool,
    pub supports_image_gen: bool,
    pub supports_inpainting: bool,
    pub supports_qa: bool,
    pub supports_captions: bool,
    pub supports_edits: bool,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            vision: Provider::from_env("EKPHRASIS_VISION_PROVIDER"),
            image: Provider::from_env("EKPHRASIS_IMAGE_PROVIDER"),
            image_edits: std::env::var("EKPHRASIS_IMAGE_EDITS").as_deref() == Ok("1"),
        }
    }

    fn image_role(self, role: Role) -> bool {
        role == Role::Image || (role == Role::Edit && self.image_edits)
    }

    pub fn provider(self, role: Role) -> Provider {
        if self.image_role(role) {
            self.image
        } else {
            self.vision
        }
    }

    pub fn validate(self, role: Role, codex_found: bool) -> Result<()> {
        match self.provider(role) {
            Provider::Codex if codex_found => Ok(()),
            Provider::Codex => Err(Error::Provider("codex CLI not found on PATH".into())),
            provider => http::Api::new(provider, self.image_role(role), None).map(|_| ()),
        }
    }

    pub fn capabilities(self, codex_found: bool) -> Capabilities {
        let vision = self.validate(Role::Vision, codex_found).is_ok();
        let image = self.validate(Role::Image, codex_found).is_ok();
        Capabilities {
            supports_recipes: vision,
            supports_qa: vision,
            supports_captions: vision,
            supports_image_gen: image,
            supports_inpainting: image,
            supports_edits: if self.image_edits { image } else { vision },
        }
    }
}

// Separate contracts keep structured backends independent from artifact generation.
pub trait VisionProvider: Send + Sync {
    fn complete(
        &self,
        prompt: String,
        images: Vec<Vec<u8>>,
    ) -> impl std::future::Future<Output = Result<String>> + Send;
}

pub trait ImageProvider: Send + Sync {
    fn edit(
        &self,
        instruction: String,
        images: Vec<Vec<u8>>,
    ) -> impl std::future::Future<Output = Result<Vec<u8>>> + Send;
}

pub struct ProviderRunner {
    config: Config,
    codex: ProcessRunner,
    segmenter: Arc<dyn Segmenter>,
}

impl ProviderRunner {
    pub fn new(config: Config, segmenter: Arc<dyn Segmenter>) -> Self {
        Self {
            config,
            segmenter,
            codex: ProcessRunner::default(),
        }
    }
}

impl Runner for ProviderRunner {
    fn is_codex(&self, role: Role) -> bool {
        self.config.provider(role) == Provider::Codex
    }

    fn validate(&self, role: Role) -> Result<()> {
        self.config.validate(role, which::which("codex").is_ok())
    }

    fn run<'a>(
        &'a self,
        req: Request,
        cancel: CancellationToken,
        log: Option<Log>,
    ) -> RunFuture<'a> {
        Box::pin(async move {
            let task = req
                .task
                .as_ref()
                .ok_or_else(|| Error::Provider("Missing task type".into()))?;
            let role = task.role();
            if self.is_codex(role) {
                return self.codex.run(req, cancel, log).await;
            }
            let provider = self.config.provider(role);
            let image = self.config.image_role(role);
            let api = http::Api::new(provider, image, req.model.as_deref())?;
            if let Some(log) = &log {
                log(&format!("Sending request to {provider}"));
            }
            let started = SystemTime::now();
            let execute = async {
                let images = prepare_images(&req, image).await?;
                if image {
                    run_image(&api, &req, task, images).await
                } else {
                    run_structured(&api, &req, task, images, self.segmenter.as_ref()).await
                }
            };
            let (reply, recipe) = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(Error::Cancelled("Cancelled".into())),
                reply = execute => reply?,
            };
            Ok(CodexRun {
                last_message: reply,
                recipe,
                thread_id: None,
                returncode: Some(0),
                started,
                log: vec![],
            })
        })
    }
}

fn save_png(dir: &Path, output: &str, image: &DynamicImage) -> Result<()> {
    let mut parts = Path::new(output).components();
    if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some() {
        return Err(Error::BadInput("Invalid provider output name".into()));
    }
    let file = std::fs::File::create_new(dir.join(output))?;
    image
        .write_to(file, ImageFormat::Png)
        .map_err(|e| Error::Image(e.to_string()))
}

fn parse_reply(text: &str) -> Result<Value> {
    let text = text.trim();
    let raw = text
        .strip_prefix("```json")
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(text);
    serde_json::from_str(raw)
        .map_err(|_| Error::Provider("Expected a complete JSON response".into()))
}

async fn prepare_images(req: &Request, image: bool) -> Result<Vec<Vec<u8>>> {
    // Re-encode without filenames or metadata. Only structured tasks use thumbnails.
    let paths = req.images.clone();
    tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .map(|path| {
                let mut pixels = image::open(path).map_err(|e| Error::Image(e.to_string()))?;
                if !image && pixels.width().max(pixels.height()) > 1280 {
                    pixels = pixels.thumbnail(1280, 1280);
                }
                let mut data = Cursor::new(Vec::new());
                pixels
                    .write_to(&mut data, ImageFormat::Png)
                    .map_err(|e| Error::Image(e.to_string()))?;
                Ok(data.into_inner())
            })
            .collect::<Result<Vec<_>>>()
    })
    .await
    .map_err(|_| Error::Provider("Failed to prepare images".into()))?
}

async fn run_image(
    api: &impl ImageProvider,
    req: &Request,
    task: &Task,
    images: Vec<Vec<u8>>,
) -> Result<(String, Option<Value>)> {
    let (instruction, output) = match task {
        Task::Generate {
            instruction,
            output,
        }
        | Task::Edit {
            instruction,
            output,
        } => (instruction, output.as_str()),
        Task::Inpaint { instruction } => (instruction, "fill_out.png"),
        _ => return Err(Error::Provider("Expected an image task".into())),
    };
    let bytes = api.edit(instruction.clone(), images).await?;
    let pixels = image::load_from_memory(&bytes)
        .map_err(|_| Error::Provider("Invalid generated image".into()))?;
    save_png(&req.workdir, output, &pixels)?;
    Ok(("Generated image".into(), None))
}

async fn run_structured(
    api: &impl VisionProvider,
    req: &Request,
    task: &Task,
    images: Vec<Vec<u8>>,
    segmenter: &dyn Segmenter,
) -> Result<(String, Option<Value>)> {
    let prompt = match task {
        Task::Caption | Task::Qa => req.prompt.clone(),
        Task::Edit { instruction, .. } => format!("Return only JSON with non-empty ops and a short summary. Use this recipe schema. No external files or LUTs. {}\nPhoto edit: {instruction}", ek_codex::runner::edit_ops()),
        Task::Compile { brief } => format!("Return only JSON with kind script, brief, summary and a non-empty ops array. No external files or LUTs. Two images, when present, are before and after. {}\nStyle: {brief}", ek_codex::prompts::RECIPE_OPS),
        _ => return Err(Error::Provider("Expected a structured task".into())),
    };
    let reply = api.complete(prompt, images).await?;
    if matches!(task, Task::Caption) {
        return Ok((reply, None));
    }
    let mut spec = parse_reply(&reply)?;
    if matches!(task, Task::Qa) {
        if !matches!(spec["score"].as_u64(), Some(1..=10)) || !spec["reason"].is_string() {
            return Err(Error::Provider("Invalid QA score or reason".into()));
        }
        return Ok((spec.to_string(), None));
    }
    let recipe = ek_imaging::tools::inline_recipe(&spec)?;
    let snapshot = if let Task::Edit { output, .. } = task {
        let source = req
            .images
            .first()
            .ok_or_else(|| Error::BadInput("Missing image".into()))?;
        let pixels = image::open(source).map_err(|e| Error::Image(e.to_string()))?;
        let result = recipe.apply_with_masks(&pixels, &|source, im| {
            ek_masks::segment::recipe_mask(segmenter, source, im)
        })?;
        save_png(&req.workdir, output, &result)?;
        Some(recipe.snapshot())
    } else {
        spec["kind"] = "script".into();
        ek_core::meta::write_json(&req.workdir.join("style.json"), &spec)?;
        None
    };
    Ok((
        spec["summary"].as_str().unwrap_or("Applied recipe").into(),
        snapshot,
    ))
}
