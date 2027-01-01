use fs2::FileExt;
use image::{DynamicImage, Rgb, RgbImage};
use lumo_codex::prompts::{COMPILE_TEMPLATE, RECIPE_OPS};
use lumo_codex::runner::{format_prompt, renderer_arg, CodexRunner, Log, Request, Role, Task};
use lumo_core::meta::{Extra, StyleMeta};
use lumo_core::store::{branch_history, current_version, new_id, now, Root};
use lumo_core::{Error, Result};
use lumo_imaging::color::{apply_lut, write_cube, LUT_SIZE};
use lumo_imaging::recipe::{MaskResolver, Recipe};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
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
    /// `lumo` binary Codex calls to render recipes (`style-render`).
    pub renderer: Option<PathBuf>,
    pub resolve_mask: Arc<MaskResolver<'static>>,
    pub logs: Mutex<HashMap<String, Vec<String>>>,
    pub codex_slots: Arc<tokio::sync::Semaphore>,
    pub local_slots: Arc<tokio::sync::Semaphore>,
    pub photo_locks: Arc<lumo_core::locks::PhotoLocks>,
    /// Generation counter for styles and batches: grows on log lines, saves and batch progress.
    pub changes: tokio::sync::watch::Sender<u64>,
}
impl Styles {
    pub fn new(root: Root, runner: Arc<dyn CodexRunner>) -> Arc<Self> {
        Arc::new(Self {
            root,
            runner,
            renderer: None,
            resolve_mask: Arc::new(|_, _| {
                Err(Error::BadInput(
                    "mask requires a segmentation provider".into(),
                ))
            }),
            logs: Mutex::new(HashMap::new()),
            codex_slots: Arc::new(tokio::sync::Semaphore::new(2)),
            local_slots: Arc::new(tokio::sync::Semaphore::new(
                std::thread::available_parallelism()
                    .map_or(1, usize::from)
                    .min(2),
            )),
            photo_locks: lumo_core::locks::PhotoLocks::new(),
            changes: tokio::sync::watch::channel(0).0,
        })
    }
    pub fn log(&self, sid: &str, line: &str) {
        self.logs
            .lock()
            .unwrap()
            .entry(sid.into())
            .or_default()
            .push(line.into());
        self.bump();
    }

    /// Receiver that sees the generation counter grow on every style or batch change.
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changes.subscribe()
    }

    pub fn bump(&self) {
        lumo_core::jobs::bump(&self.changes);
    }

    fn save(&self, style: &StyleMeta) -> Result<()> {
        self.root.save_style(style)?;
        self.bump();
        Ok(())
    }

    pub async fn run_ai(
        &self,
        request: Request,
        cancel: CancellationToken,
        log: Option<Log>,
    ) -> Result<lumo_codex::runner::CodexRun> {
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

    /// Store the validated LUT as an independent, ready-to-use local style.
    pub fn import_lut(&self, path: &Path, name: Option<&str>) -> Result<StyleMeta> {
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cube"))
        {
            return Err(Error::BadInput("Choose a .cube file".into()));
        }
        let name = name.or_else(|| path.file_stem()?.to_str()).unwrap_or("LUT");
        let mut style = self.blank(name, vec![]);
        let dir = self.root.styles().join(&style.id);
        std::fs::create_dir(&dir)?;
        let result = (|| {
            let cube = dir.join("style.cube");
            std::fs::copy(path, &cube)?;
            let lut = lumo_imaging::color::read_cube(&cube)?;
            style.status = "ready".into();
            style.kind = Some("lut".into());
            style.extra.insert(
                "lut".into(),
                json!({"file":"style.cube","ok":true,"size":lut.size,"imported":true}),
            );
            self.save(&style)?;
            Ok(style)
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(dir);
        }
        result
    }

    pub fn create_text(&self, name: &str, text: &str) -> Result<StyleMeta> {
        self.create_sample_style(name, parse_steps(text)?, None)
    }

    /// Save a validated, self-contained script style without starting a provider.
    pub fn create_recipe(&self, name: &str, recipe: &Value) -> Result<StyleMeta> {
        lumo_imaging::tools::inline_recipe(recipe)?;
        let spec = json!({
            "version":lumo_imaging::recipe::RECIPE_VERSION,
            "kind":"script","ops":recipe["ops"],
            "brief":recipe["brief"].as_str().unwrap_or(name),
            "summary":recipe["summary"].as_str().unwrap_or(name),
        });
        self.create_sample_style(name, vec![spec["ops"].to_string()], Some(spec))
    }

    fn create_sample_style(
        &self,
        name: &str,
        steps: Vec<String>,
        recipe: Option<Value>,
    ) -> Result<StyleMeta> {
        let mut style = self.blank(name, steps);
        style.sample = Some("sample.png".into());
        let dir = self.root.styles().join(&style.id);
        std::fs::create_dir(&dir)?;
        let result = (|| {
            sample()
                .save(dir.join("sample.png"))
                .map_err(|e| Error::Image(e.to_string()))?;
            if let Some(recipe) = recipe {
                lumo_core::meta::write_json(&dir.join("style.json"), &recipe)?;
                style.status = "ready".into();
                style.kind = Some("script".into());
                style.brief = recipe["brief"].as_str().unwrap_or_default().into();
                style.summary = recipe["summary"].as_str().unwrap_or_default().into();
                style.extra.insert("compiled".into(), json!(now()));
            }
            self.save(&style)?;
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
        let chain = lumo_core::store::version_chain(&meta, meta.current)?;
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
            std::fs::copy(
                self.root.version_input(pid, &before.file)?.path(),
                dir.join(before_name),
            )?;
            std::fs::copy(
                self.root.version_input(pid, &after.file)?.path(),
                dir.join("ref_after.png"),
            )?;
            self.save(&style)?;
            Ok(style)
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(dir);
        }
        result
    }

    /// Copy style `sid` under a new id. Script, LUT and references come along, so the copy works at once.
    /// An empty `name` gives "<original> (копия)".
    pub fn duplicate(&self, sid: &str, name: &str) -> Result<StyleMeta> {
        let _guard = self.read_lock(sid)?;
        let source = self.root.load_style(sid)?;
        if source.status == "compiling" {
            return Err(Error::Busy);
        }
        let mut style = source.clone();
        style.id = new_id();
        style.name = if name.trim().is_empty() {
            format!("{} (копия)", source.name)
        } else {
            name.trim().into()
        };
        style.created = now();
        style.extra.insert(
            "forked_from".into(),
            json!({"id":source.id,"name":source.name}),
        );
        let from = self.root.style_dir(sid)?;
        let dir = self.root.styles().join(&style.id);
        std::fs::create_dir(&dir)?;
        let result = (|| {
            for entry in std::fs::read_dir(&from)? {
                let entry = entry?;
                if entry.file_type()?.is_file() && entry.file_name() != ".lock" {
                    std::fs::copy(entry.path(), dir.join(entry.file_name()))?;
                }
            }
            self.save(&style)?;
            Ok(style)
        })();
        if result.is_err() {
            let _ = std::fs::remove_dir_all(dir);
        }
        result
    }

    /// Rename style `sid` and replace its steps (one per line).
    /// Returns `true` when the steps changed: the style then needs a recompile.
    pub fn edit(&self, sid: &str, name: &str, text: &str) -> Result<(StyleMeta, bool)> {
        let steps = parse_steps(text)?;
        let _guard = self.lock(sid)?;
        let mut style = self.root.load_style(sid)?;
        if style.status == "compiling" {
            return Err(Error::Busy);
        }
        if !name.trim().is_empty() {
            style.name = name.trim().into();
        }
        let changed = style.steps != steps;
        if changed {
            style.steps = steps;
            style.extra.insert("steps_edited".into(), json!(true));
        }
        self.save(&style)?;
        Ok((style, changed))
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
            status: "draft".into(),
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
            "script" if self.recipe(sid).is_ok() => {}
            "lut" if dir.join("style.cube").is_file() => {
                lumo_imaging::color::read_cube(&dir.join("style.cube"))?;
            }
            "generative" => {}
            _ => return Err(Error::BadInput("style mode is unavailable".into())),
        }
        style.kind = Some(kind.into());
        self.save(&style)?;
        Ok(style)
    }
    pub fn set_settings(&self, sid: &str, settings: Settings) -> Result<StyleMeta> {
        let _guard = self.lock(sid)?;
        let mut style = self.root.load_style(sid)?;
        style
            .extra
            .insert("settings".into(), json!(settings.normalized()));
        self.save(&style)?;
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

    /// Reserve the style before reporting "compiling", including when called
    /// concurrently from multiple MCP clients or while a batch is reading it.
    fn begin_compile(&self, sid: &str, overwrite: bool) -> Result<(StyleMeta, StyleGuard)> {
        self.runner.validate(Role::Vision)?;
        let guard = self.lock(sid)?;
        let mut style = self.root.load_style(sid)?;
        if style.status == "ready" && !overwrite {
            return Err(Error::BadInput(
                "recompilation replaces style assets, set overwrite to true".into(),
            ));
        }
        style.status = "compiling".into();
        self.save(&style)?;
        Ok((style, guard))
    }

    pub fn start_compile(self: &Arc<Self>, sid: &str, overwrite: bool) -> Result<()> {
        let handle =
            tokio::runtime::Handle::try_current().map_err(|e| Error::Codex(e.to_string()))?;
        let (style, guard) = self.begin_compile(sid, overwrite)?;
        let service = self.clone();
        let sid = sid.to_owned();
        handle.spawn(async move {
            if let Err(e) = service
                .compile_locked(&sid, style, guard, CancellationToken::new())
                .await
            {
                eprintln!("style {sid}: {e}");
            }
        });
        Ok(())
    }

    pub async fn compile(
        self: &Arc<Self>,
        sid: &str,
        cancel: CancellationToken,
    ) -> Result<StyleMeta> {
        let (style, guard) = self.begin_compile(sid, true)?;
        self.compile_locked(sid, style, guard, cancel).await
    }

    async fn compile_locked(
        self: &Arc<Self>,
        sid: &str,
        mut style: StyleMeta,
        _guard: StyleGuard,
        cancel: CancellationToken,
    ) -> Result<StyleMeta> {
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
        self.save(&style)?;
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
        let dir = self.root.style_dir(&sid)?;
        let mut images = Vec::new();
        let ref_block = if let (Some(before), Some(after)) = (&style.ref_before, &style.ref_after) {
            images.extend([dir.join(before), dir.join(after)]);
            if style.extra.get("steps_edited").and_then(Value::as_bool) == Some(true) {
                format!("\nReference pair (attached, in this order): `{before}` = photo BEFORE the style, `{after}` = the same photo AFTER an earlier version of the steps. The steps above were edited since: follow the steps where they differ from the reference, and use the reference for everything else.\n")
            } else {
                format!("\nReference pair (attached, in this order): `{before}` = photo BEFORE the style, `{after}` = the same photo AFTER all the edits above. This is the target look.\n")
            }
        } else if let Some(sample) = &style.sample {
            images.push(dir.join(sample));
            format!("\nA sample photo `{sample}` is attached; use it for testing.\n")
        } else {
            String::new()
        };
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
                ("ops", RECIPE_OPS),
                ("ref_block", &ref_block),
                ("test_in", test_in),
                (
                    "test_block",
                    &self.test_block(test_in, style.ref_after.as_deref()),
                ),
            ],
        );
        let service = Arc::clone(self);
        let log_id = sid.clone();
        let log: Log = Arc::new(move |line| service.log(&log_id, line));
        let run = self
            .run_ai(
                Request::new(&dir, prompt, images).task(Task::Compile { brief: steps }),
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
            let check = self
                .check_recipe(
                    &sid,
                    &dir,
                    test_in,
                    style.ref_after.as_deref(),
                    cancel.clone(),
                )
                .await;
            match check {
                Ok(()) => {}
                Err(Error::Cancelled(message)) => return Err(Error::Cancelled(message)),
                Err(e) if !self.runner.is_codex(Role::Vision) => return Err(e),
                // A missing model must not turn a selective local style into a
                // potentially billable generative batch.
                Err(e)
                    if spec["ops"]
                        .as_array()
                        .is_some_and(|ops| ops.iter().any(|op| op.get("mask").is_some())) =>
                {
                    return Err(e)
                }
                Err(e) => {
                    self.log(
                        &sid,
                        &format!("⚠ рецепт style.json не прошёл проверку ({e}) — переключаюсь на генеративный режим"),
                    );
                    kind = "generative";
                }
            }
        }
        let lut = if kind == "script" {
            match self.bake_lut(style) {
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

    /// The recipe of a script style: the `ops` in `style.json`.
    pub fn recipe(&self, sid: &str) -> Result<Recipe> {
        let dir = self.root.style_dir(sid)?;
        let spec: Value = std::fs::read(dir.join("style.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Value::Null);
        if Recipe::has_ops(&spec) {
            return Recipe::from_value(&spec, &dir);
        }
        Err(Error::BadInput(if dir.join("style.py").is_file() {
            "старый стиль со style.py больше не поддерживается — перекомпилируйте стиль".into()
        } else {
            "у стиля нет рецепта style.json".into()
        }))
    }

    /// Run a script style on `src`, writing a PNG to `out`.
    pub async fn run_script(
        &self,
        sid: &str,
        src: &Path,
        out: &Path,
        cancel: CancellationToken,
    ) -> Result<Value> {
        let recipe = self.recipe(sid)?;
        let snapshot = recipe.snapshot();
        render_recipe(recipe, src, out, cancel, self.resolve_mask.clone()).await?;
        Ok(snapshot)
    }

    fn test_block(&self, test_in: &str, reference: Option<&str>) -> String {
        match &self.renderer {
            Some(bin) => {
                let compare = reference.map_or(String::new(), |r| format!(" --compare {r}"));
                format!(
                    "Test it with `{} style-render style.json {test_in} style_test.png{compare}` \
                     (it prints the size{}) and iterate on the numbers until the result matches the \
                     target look closely.",
                    renderer_arg(bin),
                    if reference.is_some() {
                        " and the mean absolute difference to the reference, 0..255"
                    } else {
                        ""
                    }
                )
            }
            None => "Lumo validates the recipe after you finish; keep every value inside the documented ranges.".into(),
        }
    }

    /// Parse the recipe Codex wrote, render it on the test photo and report the distance to the reference.
    async fn check_recipe(
        &self,
        sid: &str,
        dir: &Path,
        test_in: &str,
        ref_after: Option<&str>,
        cancel: CancellationToken,
    ) -> Result<()> {
        let spec: Value = std::fs::read(dir.join("style.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Value::Null);
        let recipe = Recipe::from_value(&spec, dir)?;
        let out = dir.join("style_test.png");
        render_recipe(
            recipe,
            &dir.join(test_in),
            &out,
            cancel,
            self.resolve_mask.clone(),
        )
        .await?;
        self.log(sid, "✓ рецепт style.json проверен локально");
        if let Some(reference) = ref_after {
            if let (Ok(a), Ok(b)) = (image::open(&out), image::open(dir.join(reference))) {
                match mae(&a, &b) {
                    Some(mae) => {
                        self.log(sid, &format!("  отличие от эталона: MAE {mae:.2} из 255"))
                    }
                    None => self.log(
                        sid,
                        &format!(
                            "  размер {}×{} не совпадает с эталоном {}×{}",
                            a.width(),
                            a.height(),
                            b.width(),
                            b.height()
                        ),
                    ),
                }
            }
        }
        Ok(())
    }

    pub fn bake_lut(&self, style: &StyleMeta) -> Result<Value> {
        let dir = self.root.style_dir(&style.id)?;
        let recipe = self.recipe(&style.id)?;
        let partial = !recipe.is_color_only();
        let lut = recipe.bake_lut(LUT_SIZE)?;
        write_cube(&dir.join("style.cube"), &lut, &style.name)?;
        let mut info = json!({"ok":true,"file":"style.cube","size":LUT_SIZE});
        if partial {
            info["partial"] = json!(true);
        }
        if let Some(source) = style.ref_before.as_deref().or(style.sample.as_deref()) {
            if let (Ok(src), Ok(script)) = (
                image::open(dir.join(source)),
                image::open(dir.join("style_test.png")),
            ) {
                if let Some(mae) = mae(&apply_lut(&src, &lut), &script) {
                    info["mae"] = json!((mae * 100.0).round_ties_even() / 100.0);
                }
            }
        }
        self.log(
            &style.id,
            if partial {
                "✓ LUT 17³ запечён (только глобальный цвет, без масок, нормализации, пространственных эффектов и геометрии)"
            } else {
                "✓ LUT 17³ запечён"
            },
        );
        Ok(info)
    }
}

/// Mean absolute difference per channel byte, `None` if sizes differ.
fn mae(a: &DynamicImage, b: &DynamicImage) -> Option<f64> {
    if (a.width(), a.height()) != (b.width(), b.height()) {
        return None;
    }
    let (a, b) = (a.to_rgb8(), b.to_rgb8());
    Some(
        a.as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(x, y)| f64::from(x.abs_diff(*y)))
            .sum::<f64>()
            / a.as_raw().len().max(1) as f64,
    )
}

/// Render a recipe off the async runtime; the output is always PNG.
async fn render_recipe(
    recipe: Recipe,
    src: &Path,
    out: &Path,
    cancel: CancellationToken,
    resolve_mask: Arc<MaskResolver<'static>>,
) -> Result<()> {
    let (src, out) = (src.to_owned(), out.to_owned());
    let task = tokio::task::spawn_blocking(move || {
        let image = lumo_imaging::preview::open_image(&src)?;
        recipe
            .apply_with_masks(&image, resolve_mask.as_ref())?
            .save_with_format(&out, image::ImageFormat::Png)
            .map_err(|e| Error::Image(e.to_string()))
    });
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(Error::Cancelled("Отменено".into())),
        r = task => r.map_err(|e| Error::Image(e.to_string()))?,
    }
}

pub struct StyleGuard(std::fs::File);
impl Drop for StyleGuard {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

/// One step per non-empty line.
fn parse_steps(text: &str) -> Result<Vec<String>> {
    let steps: Vec<_> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if steps.is_empty() {
        return Err(Error::BadInput("empty prompt".into()));
    }
    Ok(steps)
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
