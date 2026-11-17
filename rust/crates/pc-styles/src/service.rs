use fs2::FileExt;
use image::{DynamicImage, Rgb, RgbImage};
use pc_codex::prompts::COMPILE_TEMPLATE;
use pc_codex::python::Python;
use pc_codex::runner::{format_prompt, run_style_script, CodexRunner, Log, Request};
use pc_core::meta::{Extra, StyleMeta};
use pc_core::store::{branch_history, current_version, new_id, now, Root};
use pc_core::{Error, Result};
use pc_imaging::color::{apply_lut, make_chart, read_chart, write_cube, LUT_SIZE};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub harmonize: bool,
    pub harmonize_strength: f64,
    pub qa: bool,
    pub qa_threshold: u8,
    pub qa_attempts: u8,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            harmonize: true,
            harmonize_strength: 0.6,
            qa: true,
            qa_threshold: 7,
            qa_attempts: 2,
        }
    }
}
impl Settings {
    pub fn normalized(mut self) -> Self {
        self.harmonize_strength = self.harmonize_strength.clamp(0.0, 1.0);
        self.qa_threshold = self.qa_threshold.clamp(1, 10);
        self.qa_attempts = self.qa_attempts.clamp(1, 4);
        self
    }
    pub fn from_style(style: &StyleMeta) -> Self {
        serde_json::from_value(
            style
                .extra
                .get("settings")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or(json!({})),
        )
        .unwrap_or_default()
    }
}

pub struct Styles {
    pub root: Root,
    pub runner: Arc<dyn CodexRunner>,
    pub python: Option<Python>,
    pub logs: Mutex<HashMap<String, Vec<String>>>,
    pub codex_slots: Arc<tokio::sync::Semaphore>,
    pub local_slots: Arc<tokio::sync::Semaphore>,
    pub photo_locks: Arc<pc_core::locks::PhotoLocks>,
}
impl Styles {
    pub fn new(root: Root, runner: Arc<dyn CodexRunner>, python: Option<Python>) -> Arc<Self> {
        Arc::new(Self {
            root,
            runner,
            python,
            logs: Mutex::new(HashMap::new()),
            codex_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            local_slots: Arc::new(tokio::sync::Semaphore::new(
                std::thread::available_parallelism()
                    .map_or(1, usize::from)
                    .min(2),
            )),
            photo_locks: pc_core::locks::PhotoLocks::new(),
        })
    }
    pub fn log(&self, sid: &str, line: &str) {
        self.logs
            .lock()
            .unwrap()
            .entry(sid.into())
            .or_default()
            .push(line.into());
    }

    pub async fn run_codex(
        &self,
        request: Request,
        cancel: CancellationToken,
        log: Option<Log>,
    ) -> Result<pc_codex::runner::CodexRun> {
        let _slot = tokio::select! {
            biased;
            _=cancel.cancelled()=>return Err(Error::Cancelled("Отменено".into())),
            slot=self.codex_slots.acquire()=>slot.map_err(|e|Error::Codex(e.to_string()))?
        };
        self.runner.run(request, cancel, log).await
    }
    pub fn log_lines(&self, sid: &str) -> Vec<String> {
        self.logs
            .lock()
            .unwrap()
            .get(sid)
            .cloned()
            .unwrap_or_else(|| {
                self.root
                    .load_style(sid)
                    .ok()
                    .and_then(|s| {
                        s.extra
                            .get("compile_log")
                            .and_then(|v| serde_json::from_value(v.clone()).ok())
                    })
                    .unwrap_or_default()
            })
    }

    pub fn create_text(&self, name: &str, text: &str) -> Result<StyleMeta> {
        let steps: Vec<_> = text
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if steps.is_empty() {
            return Err(Error::BadInput("empty prompt".into()));
        }
        let mut style = self.blank(name, steps);
        style.sample = Some("sample.png".into());
        let dir = self.root.styles().join(&style.id);
        std::fs::create_dir(&dir)?;
        let result = (|| {
            sample()
                .save(dir.join("sample.png"))
                .map_err(|e| Error::Image(e.to_string()))?;
            self.root.save_style(&style)?;
            Ok(style)
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(dir);
        }
        result
    }

    pub fn create_photo(&self, name: &str, pid: &str) -> Result<StyleMeta> {
        let meta = self.root.load_meta(pid)?;
        let steps = branch_history(&meta, meta.current)?;
        if steps.is_empty() {
            return Err(Error::BadInput(
                "У фото нет правок — сначала отредактируйте его".into(),
            ));
        }
        let chain = pc_core::store::version_chain(&meta, meta.current)?;
        let before = chain[0];
        let after = current_version(&meta)?;
        let ext = std::path::Path::new(&before.file)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("png");
        let mut style = self.blank(name, steps);
        let before_name = format!("ref_before.{ext}");
        style.ref_before = Some(before_name.clone());
        style.ref_after = Some("ref_after.png".into());
        style.extra.insert(
            "source".into(),
            json!({"photo":pid,"photo_name":meta.name,"version":meta.current}),
        );
        let dir = self.root.styles().join(&style.id);
        std::fs::create_dir(&dir)?;
        let result = (|| {
            let pdir = self.root.photo_dir(pid)?;
            std::fs::copy(pdir.join(&before.file), dir.join(before_name))?;
            std::fs::copy(pdir.join(&after.file), dir.join("ref_after.png"))?;
            self.root.save_style(&style)?;
            Ok(style)
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(dir);
        }
        result
    }

    fn blank(&self, name: &str, steps: Vec<String>) -> StyleMeta {
        let id = new_id();
        let mut extra = Extra::new();
        extra.insert("settings".into(), json!(Settings::default()));
        extra.insert("source".into(), Value::Null);
        StyleMeta {
            id: id.clone(),
            name: if name.trim().is_empty() {
                format!("Стиль {}", &id[..4])
            } else {
                name.trim().into()
            },
            created: now(),
            steps,
            status: "compiling".into(),
            kind: None,
            brief: String::new(),
            summary: String::new(),
            ref_before: None,
            ref_after: None,
            sample: None,
            extra,
        }
    }

    pub fn set_kind(&self, sid: &str, kind: &str) -> Result<StyleMeta> {
        let _guard = self.lock(sid)?;
        let mut style = self.root.load_style(sid)?;
        if style.status == "compiling" {
            return Err(Error::Busy);
        }
        let dir = self.root.style_dir(sid)?;
        match kind {
            "script"
                if dir.join("style.py").is_file()
                    && self.python.as_ref().is_some_and(|p| p.has_pillow) => {}
            "lut" if dir.join("style.cube").is_file() => {
                pc_imaging::color::read_cube(&dir.join("style.cube"))?;
            }
            "generative" => {}
            _ => return Err(Error::BadInput("style mode is unavailable".into())),
        }
        style.kind = Some(kind.into());
        self.root.save_style(&style)?;
        Ok(style)
    }
    pub fn set_settings(&self, sid: &str, settings: Settings) -> Result<StyleMeta> {
        let _guard = self.lock(sid)?;
        let mut style = self.root.load_style(sid)?;
        style
            .extra
            .insert("settings".into(), json!(settings.normalized()));
        self.root.save_style(&style)?;
        Ok(style)
    }

    pub fn lock(&self, sid: &str) -> Result<StyleGuard> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.style_dir(sid)?.join(".lock"))?;
        file.try_lock_exclusive().map_err(|e| {
            if e.kind() == fs2::lock_contended_error().kind() {
                Error::Busy
            } else {
                Error::Io(e)
            }
        })?;
        Ok(StyleGuard(file))
    }

    pub fn read_lock(&self, sid: &str) -> Result<StyleGuard> {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.style_dir(sid)?.join(".lock"))?;
        FileExt::try_lock_shared(&file).map_err(|e| {
            if e.kind() == fs2::lock_contended_error().kind() {
                Error::Busy
            } else {
                Error::Io(e)
            }
        })?;
        Ok(StyleGuard(file))
    }

    pub async fn compile(
        self: &Arc<Self>,
        sid: &str,
        cancel: CancellationToken,
    ) -> Result<StyleMeta> {
        let _guard = self.lock(sid)?;
        let mut style = self.root.load_style(sid)?;
        style.status = "compiling".into();
        self.root.save_style(&style)?;
        self.logs.lock().unwrap().insert(sid.into(), Vec::new());
        let dir = self.root.style_dir(sid)?;
        let result = async {
            for name in ["style.py", "style.json", "style_test.png", "style.cube"] {
                match std::fs::remove_file(dir.join(name)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
            }
            self.compile_inner(&mut style, cancel).await
        }
        .await;
        if let Err(err) = &result {
            style.status = "error".into();
            style.extra.insert("error".into(), json!(err.to_string()));
            self.log(sid, &format!("✖ {err}"));
        }
        let logs = self.logs.lock().unwrap().remove(sid).unwrap_or_default();
        style.extra.insert(
            "compile_log".into(),
            json!(&logs[logs.len().saturating_sub(60)..]),
        );
        self.root.save_style(&style)?;
        result.map(|_| style)
    }

    async fn compile_inner(
        self: &Arc<Self>,
        style: &mut StyleMeta,
        cancel: CancellationToken,
    ) -> Result<()> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled("Отменено".into()));
        }
        let sid = style.id.clone();
        if !self.python.as_ref().is_some_and(|p| p.has_pillow) {
            self.log(
                &sid,
                "Python с Pillow/numpy недоступен — выбран генеративный режим",
            );
            style.status = "ready".into();
            style.kind = Some("generative".into());
            style.brief = style.steps.join("\n");
            style.summary = "Генеративный стиль".into();
            style.extra.insert("compiled".into(), json!(now()));
            style.extra.insert("error".into(), Value::Null);
            return Ok(());
        }
        let dir = self.root.style_dir(&sid)?;
        let mut images = Vec::new();
        let ref_block = if let (Some(before), Some(after)) = (&style.ref_before, &style.ref_after) {
            images.extend([dir.join(before), dir.join(after)]);
            format!("\nReference pair (attached, in this order): `{before}` = photo BEFORE the style, `{after}` = the same photo AFTER all the edits above. This is the target look.\n")
        } else if let Some(sample) = &style.sample {
            images.push(dir.join(sample));
            format!("\nA sample photo `{sample}` is attached; use it for testing.\n")
        } else {
            String::new()
        };
        let python = self.python.as_ref().unwrap();
        let interpreter = python.path.display().to_string();
        let steps = style
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{}. {s}", i + 1))
            .collect::<Vec<_>>()
            .join("\n");
        let test_in = style
            .ref_before
            .as_deref()
            .or(style.sample.as_deref())
            .unwrap_or("sample.png");
        let prompt = format_prompt(
            COMPILE_TEMPLATE,
            &[
                ("steps", &steps),
                ("ref_block", &ref_block),
                ("python", &interpreter),
                ("test_in", test_in),
            ],
        );
        let service = Arc::clone(self);
        let log_id = sid.clone();
        let log: Log = Arc::new(move |line| service.log(&log_id, line));
        let run = self
            .run_codex(
                Request::new(&dir, prompt, images),
                cancel.clone(),
                Some(log),
            )
            .await?;
        if run.returncode != Some(0) {
            return Err(Error::Codex(format!(
                "codex exited with {:?}",
                run.returncode
            )));
        }
        let spec: Value = std::fs::read(dir.join("style.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(json!({}));
        let mut kind = if spec["kind"] == "script" {
            "script"
        } else {
            "generative"
        };
        if kind == "script" {
            let check = run_style_script(
                python,
                &dir.join("style.py"),
                &dir.join(test_in),
                &dir.join("style_test.png"),
                Duration::from_secs(120),
                cancel.clone(),
            )
            .await;
            match check {
                Ok(()) => self.log(&sid, "✓ style.py проверен локально"),
                Err(Error::Cancelled(message)) => return Err(Error::Cancelled(message)),
                Err(e) => {
                    self.log(&sid,&format!("⚠ style.py не прошёл проверку ({e}) — переключаюсь на генеративный режим"));
                    kind = "generative";
                }
            }
        }
        let lut = if kind == "script" {
            match self.bake_lut(style, cancel.clone()).await {
                Ok(info) => Some(info),
                Err(Error::Cancelled(message)) => return Err(Error::Cancelled(message)),
                Err(e) => Some(json!({"ok":false,"error":e.to_string()})),
            }
        } else {
            None
        };
        if cancel.is_cancelled() {
            return Err(Error::Cancelled("Отменено".into()));
        }
        style.status = "ready".into();
        style.kind = Some(kind.into());
        style.brief = spec["brief"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| style.steps.join("\n"));
        style.summary = spec["summary"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&run.last_message)
            .into();
        style.extra.insert("lut".into(), json!(lut));
        style.extra.insert("compiled".into(), json!(now()));
        style.extra.insert("error".into(), Value::Null);
        Ok(())
    }

    pub async fn bake_lut(&self, style: &StyleMeta, cancel: CancellationToken) -> Result<Value> {
        let python = self
            .python
            .as_ref()
            .filter(|p| p.has_pillow)
            .ok_or_else(|| Error::BadInput("Python with Pillow/numpy unavailable".into()))?;
        let dir = self.root.style_dir(&style.id)?;
        let (input, output) = (dir.join("_lut_chart.png"), dir.join("_lut_chart_out.png"));
        make_chart(LUT_SIZE)?
            .save(&input)
            .map_err(|e| Error::Image(e.to_string()))?;
        let result = async {
            run_style_script(
                python,
                &dir.join("style.py"),
                &input,
                &output,
                Duration::from_secs(120),
                cancel,
            )
            .await?;
            let processed = image::open(&output).map_err(|e| Error::Image(e.to_string()))?;
            let lut = read_chart(&processed, LUT_SIZE)?.ok_or_else(|| {
                Error::BadInput("стиль меняет геометрию кадра — LUT описывает только цвет".into())
            })?;
            write_cube(&dir.join("style.cube"), &lut, &style.name)?;
            let mut info = json!({"ok":true,"file":"style.cube","size":LUT_SIZE});
            if let Some(source) = style.ref_before.as_deref().or(style.sample.as_deref()) {
                if let (Ok(src), Ok(script)) = (
                    image::open(dir.join(source)),
                    image::open(dir.join("style_test.png")),
                ) {
                    if (src.width(), src.height()) == (script.width(), script.height()) {
                        let applied = apply_lut(&src, &lut).to_rgb8();
                        let reference = script.to_rgb8();
                        let mae = applied
                            .as_raw()
                            .iter()
                            .zip(reference.as_raw())
                            .map(|(a, b)| f64::from(a.abs_diff(*b)))
                            .sum::<f64>()
                            / applied.as_raw().len().max(1) as f64;
                        info["mae"] = json!((mae * 100.0).round_ties_even() / 100.0);
                    }
                }
            }
            self.log(&style.id, "✓ LUT 17³ запечён");
            Ok(info)
        }
        .await;
        let _ = std::fs::remove_file(input);
        let _ = std::fs::remove_file(output);
        result
    }
}

pub struct StyleGuard(std::fs::File);
impl Drop for StyleGuard {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

fn sample() -> DynamicImage {
    DynamicImage::ImageRgb8(RgbImage::from_fn(1200, 800, |x, y| {
        let mut p = [
            (120 + y / 8) as u8,
            (160 - y / 10) as u8,
            (210 - y / 5) as u8,
        ];
        if ((f64::from(x) - 890.0) / 90.0).powi(2) + ((f64::from(y) - 210.0) / 90.0).powi(2) <= 1.0
        {
            p = [250, 220, 150];
        }
        if y >= 560 {
            p = [70, 110, 60];
        }
        if (200..=420).contains(&x) && (380..=600).contains(&y) {
            p = [180, 80, 60];
        }
        Rgb(p)
    }))
}
