//! Stdio MCP shares the CLI and desktop services and exposes no deletion tool.
use crate::app::App;
use base64::prelude::*;
use lumo_core::{Error, Result};
use lumo_imaging::{
    export::{encode, Format},
    review::{self, Frame},
    tools::open_version,
};
use rmcp::{model::*, service::RequestContext, RoleServer, ServerHandler, ServiceExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct McpServer {
    pub app: App,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    id: Option<String>,
    prompt: Option<String>,
    from: Option<u32>,
    path: Option<PathBuf>,
    reference: Option<bool>,
    ops: Option<Value>,
    aspect: Option<String>,
    mask_path: Option<PathBuf>,
    engine: Option<String>,
    hint: Option<String>,
    mode: Option<String>,
    color: Option<String>,
    blur: Option<u32>,
    version: Option<u32>,
    format: Option<String>,
    quality: Option<u8>,
    max_side: Option<u32>,
    out_path: Option<PathBuf>,
    overwrite: Option<bool>,
    strip_metadata: Option<bool>,
    style_id: Option<String>,
    ids: Option<Vec<String>>,
    from_original: Option<bool>,
    job_id: Option<String>,
    action: Option<lumo_styles::batches::Action>,
    test_first: Option<bool>,
    preview: Option<bool>,
    recipe: Option<Value>,
    frames: Option<Vec<Frame>>,
    columns: Option<u32>,
    name: Option<String>,
    text: Option<String>,
    from_photo: Option<String>,
}
fn required<T>(v: Option<T>, name: &str) -> Result<T> {
    v.ok_or_else(|| Error::BadInput(format!("missing {name}")))
}
fn absolute(path: PathBuf) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(Error::BadInput("absolute path required".into()));
    }
    Ok(path)
}
fn photo_job(job: lumo_core::jobs::JobRef, pid: &str) -> Result<Value> {
    let job = job.lock().unwrap();
    if job.status == lumo_core::jobs::JobStatus::Error {
        return Err(Error::Codex(job.message.clone()));
    }
    Ok(json!({"job_id":format!("photo:{pid}")}))
}

impl McpServer {
    pub fn new(app: App) -> Self {
        Self { app }
    }

    fn preview(
        &self,
        id: &str,
        version: Option<u32>,
        max_side: u32,
    ) -> Result<(u32, ContentBlock)> {
        if !(1..=1600).contains(&max_side) {
            return Err(Error::BadInput("preview max_side must be 1..1600".into()));
        }
        let (_, version, image) = open_version(&self.app.root, id, version)?;
        Ok((version.n, jpeg(&image, Some(max_side))?))
    }

    fn execute(&self, name: &str, value: Value) -> Result<Vec<ContentBlock>> {
        let a: Args = serde_json::from_value(value).map_err(|e| Error::BadInput(e.to_string()))?;
        if name == "render_preview" {
            let id = required(a.id, "id")?;
            let (n, image) = self.preview(&id, a.version, a.max_side.unwrap_or(1024))?;
            return Ok(vec![
                ContentBlock::text(json!({"id":id,"version":n}).to_string()),
                image,
            ]);
        }
        if name == "contact_sheet" {
            let sheet =
                review::contact_sheet(&self.app.root, &required(a.frames, "frames")?, a.columns)?;
            return Ok(vec![
                ContentBlock::text(json!({"frames":sheet.frames}).to_string()),
                jpeg(&sheet.image, None)?,
            ]);
        }

        let preview = a.preview.unwrap_or(false);
        let mut content = Vec::new();
        let mut result = self.execute_json(name, a, &mut content)?;
        if preview {
            // Pin the exact result. Another client may already have advanced the branch.
            let (id, version) = match name {
                "apply_tools" | "apply_recipe" | "auto_adjust" | "smart_crop" => {
                    (&result["photo"]["id"], &result["photo"]["current"])
                }
                "job_status" if result["status"] == "done" => {
                    (&result["result"]["id"], &result["result"]["version"])
                }
                _ => (&Value::Null, &Value::Null),
            };
            if let (Some(id), Some(n)) = (id.as_str(), version.as_u64()) {
                match self.preview(id, Some(n as u32), 1024) {
                    Ok((_, image)) => content.push(image),
                    // The edit committed. Don't report a failed call that the client may retry.
                    Err(e) => result["preview_error"] = json!(e.to_string()),
                }
            }
        }
        content.insert(0, ContentBlock::text(result.to_string()));
        Ok(content)
    }

    fn execute_json(&self, name: &str, a: Args, content: &mut Vec<ContentBlock>) -> Result<Value> {
        let app = &self.app;
        match name {
            "list_photos" => Ok(json!(app.root.list_photos()?)),
            "list_styles" => Ok(json!(app.root.list_styles()?)),
            "analyze_photo" => review::analyze_photo(&app.root, &required(a.id, "id")?, a.version),
            "apply_recipe" => {
                let meta = crate::service::apply_recipe(
                    app,
                    &required(a.id, "id")?,
                    lumo_imaging::tools::RecipeEdit::New {
                        base: a.from,
                        recipe: &required(a.recipe, "recipe")?,
                    },
                )?;
                Ok(json!({"photo":meta}))
            }
            "create_style" => {
                let name = required(a.name, "name")?;
                let style = match (a.text, a.from_photo, a.recipe) {
                    (Some(text), None, None) => app.styles.create_text(&name, &text)?,
                    (None, Some(id), None) => app.styles.create_photo(&name, &id)?,
                    (None, None, Some(recipe)) => app.styles.create_recipe(&name, &recipe)?,
                    _ => {
                        return Err(Error::BadInput(
                            "supply exactly one of text, from_photo or recipe".into(),
                        ))
                    }
                };
                Ok(json!(style))
            }
            "compile_style" => {
                let sid = required(a.style_id, "style_id")?;
                app.styles
                    .start_compile(&sid, a.overwrite.unwrap_or(false))?;
                Ok(json!({"id":sid, "status":"compiling"}))
            }
            "inspect_style" => {
                let sid = required(a.style_id, "style_id")?;
                let style = app.root.load_style(&sid)?;
                let mut value = json!(style);
                if style.status == "ready" && style.kind.as_deref() == Some("script") {
                    let _guard = app.styles.read_lock(&sid)?;
                    let spec = app.root.style_dir(&sid)?.join("style.json");
                    value["recipe"] = lumo_core::meta::read_json(&spec)?;
                }
                Ok(value)
            }
            "show_photo" => Ok(json!(app.root.load_meta(&required(a.id, "id")?)?)),
            "import_photo" => {
                let path = absolute(required(a.path, "path")?)?;
                let id = if a.reference.unwrap_or(false) {
                    app.root.import_reference(&path)?
                } else {
                    app.root.import_upload(
                        std::fs::File::open(&path)?,
                        path.file_name().and_then(|s| s.to_str()),
                    )?
                }
                .ok_or_else(|| Error::BadInput("invalid image".into()))?;
                Ok(json!({"id":id}))
            }
            "edit_photo" => {
                let id = required(a.id, "id")?;
                photo_job(
                    app.start_edit(&id, &required(a.prompt, "prompt")?, a.from)?,
                    &id,
                )
            }
            "apply_tools" => {
                let (meta, ops) = crate::service::apply_operations(
                    app,
                    &required(a.id, "id")?,
                    a.from,
                    &required(a.ops, "ops")?,
                )?;
                Ok(json!({"photo":meta,"ops":ops}))
            }
            "auto_adjust" | "smart_crop" => {
                use lumo_imaging::{ops::Ops, smart, tools};
                let id = required(a.id, "id")?;
                let (meta, ops) = match name {
                    "auto_adjust" => {
                        tools::apply_generated(&app.root, app.jobs.locks(), &id, a.from, |im| {
                            Ops {
                                adj: smart::auto_adjust(im),
                                ..Ops::default()
                            }
                        })?
                    }
                    _ => {
                        let aspect = required(a.aspect, "aspect")?;
                        let (w, h) = aspect
                            .split_once(':')
                            .ok_or_else(|| Error::BadInput("aspect must be W:H".into()))?;
                        let parse = |s: &str| {
                            s.parse::<f64>()
                                .map_err(|_| Error::BadInput("bad aspect".into()))
                        };
                        let (w, h) = (parse(w)?, parse(h)?);
                        if !w.is_finite()
                            || !h.is_finite()
                            || w <= 0.0
                            || h <= 0.0
                            || !(0.05..20.0).contains(&(w / h))
                        {
                            return Err(Error::BadInput("bad aspect".into()));
                        }
                        tools::apply_generated(&app.root, app.jobs.locks(), &id, a.from, |im| {
                            Ops {
                                crop: Some(smart::smart_crop(im, &Ops::default(), w / h)),
                                ..Ops::default()
                            }
                        })?
                    }
                };
                Ok(json!({"photo":meta,"ops":ops.to_json()}))
            }
            "erase" => {
                let id = required(a.id, "id")?;
                let path = absolute(required(a.mask_path, "mask_path")?)?;
                let size = lumo_masks::operations::source_size(&app.jobs, &id, a.from)?;
                let mask = lumo_masks::editing::read_mask(&std::fs::read(path)?, size)?;
                let job = lumo_masks::operations::start_erase(
                    &app.jobs,
                    Arc::clone(&app.segmenter),
                    Arc::clone(&app.runner),
                    &id,
                    lumo_masks::operations::EraseSpec {
                        base: a.from,
                        engine: required(a.engine, "engine")?,
                        hint: a.hint.unwrap_or_default(),
                        people: 0,
                        mask,
                        keep: None,
                    },
                )?;
                photo_job(job, &id)
            }
            "remove_background" => {
                let id = required(a.id, "id")?;
                let job = lumo_masks::operations::start_background(
                    &app.jobs,
                    Arc::clone(&app.segmenter),
                    &id,
                    lumo_masks::operations::BackgroundSpec {
                        base: a.from,
                        mode: required(a.mode, "mode")?,
                        color: a.color.unwrap_or_else(|| "#ffffff".into()),
                        blur: a.blur.unwrap_or(50),
                    },
                )?;
                photo_job(job, &id)
            }
            "export_photo" => self.export(a),
            "apply_style" => {
                let batch = app.batches.start_with_test(
                    &required(a.style_id, "style_id")?,
                    &required(a.ids, "ids")?,
                    a.from_original.unwrap_or(false),
                    a.test_first.unwrap_or(false),
                )?;
                Ok(json!({"job_id":format!("batch:{}",batch.lock().unwrap().id)}))
            }
            "list_batches" => Ok(json!(app.batches.list().iter().map(|b| json!({
                "job_id":format!("batch:{}",b.id), "style_id":b.style_id, "style_name":b.style_name,
                "status":b.status(), "created":b.created, "total":b.items.len(),
                "completed":b.items.iter().filter(|item|item.status=="done").count()
            })).collect::<Vec<_>>())),
            "batch_control" => {
                let id = required(a.job_id, "job_id")?;
                let bid = id
                    .strip_prefix("batch:")
                    .ok_or_else(|| Error::BadInput("expected batch job_id".into()))?;
                app.batches.control(bid, required(a.action, "action")?)?;
                Ok(json!({"job_id":id}))
            }
            "job_status" => {
                let id = required(a.job_id, "job_id")?;
                if let Some(pid) = id.strip_prefix("photo:") {
                    let job = app
                        .jobs
                        .get(pid)
                        .ok_or_else(|| Error::NotFound(id.clone()))?;
                    let mut job = job.lock().unwrap().clone();
                    job.log = job
                        .log
                        .into_iter()
                        .rev()
                        .take(50)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    let result = job.n.map(|n| json!({"id":pid,"version":n}));
                    Ok(
                        json!({"status":job.status,"log":job.log,"result":result,"message":job.message}),
                    )
                } else if let Some(bid) = id.strip_prefix("batch:") {
                    let batch = app
                        .batches
                        .get(bid)
                        .ok_or_else(|| Error::NotFound(id.clone()))?;
                    let mut batch = batch.lock().unwrap().clone();
                    let log: Vec<_> = batch
                        .items
                        .iter()
                        .flat_map(|i| i.log.iter().cloned())
                        .collect();
                    let log: Vec<_> = log
                        .into_iter()
                        .rev()
                        .take(50)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    for item in &mut batch.items {
                        item.log.clear();
                    }
                    let status = batch.status();
                    let mut result = json!({"status":status,"log":log,"result":batch});
                    if status == "review" && a.preview.unwrap_or(false) {
                        let mut frames = Vec::new();
                        for item in &batch.items {
                            if let Some(n) = item.n {
                                for version in [item.base, n] {
                                    frames.push(Frame {
                                        id: item.pid.clone(),
                                        version: Some(version),
                                    });
                                }
                            }
                        }
                        if !frames.is_empty() {
                            match review::contact_sheet(&app.root, &frames, Some(2))
                                .and_then(|sheet| jpeg(&sheet.image, None))
                            {
                                Ok(image) => content.push(image),
                                Err(e) => result["preview_error"] = json!(e.to_string()),
                            }
                        }
                    }
                    Ok(result)
                } else {
                    Err(Error::BadInput("bad job_id".into()))
                }
            }
            _ => Err(Error::BadInput(format!("unknown tool: {name}"))),
        }
    }

    fn export(&self, a: Args) -> Result<Value> {
        use crate::service::{export_photo, ExportOptions};
        let path = absolute(required(a.out_path, "out_path")?)?;
        let parent = std::fs::canonicalize(
            path.parent()
                .ok_or_else(|| Error::BadInput("bad output path".into()))?,
        )?;
        let target = parent.join(
            path.file_name()
                .ok_or_else(|| Error::BadInput("bad output name".into()))?,
        );
        // Even explicit overwrite must not destroy the application's own files.
        let root = std::fs::canonicalize(self.app.root.base())?;
        if target.starts_with(&root) {
            return Err(Error::BadInput(
                "export outside application root required".into(),
            ));
        }
        if target
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            return Err(Error::BadInput("symlink output refused".into()));
        }
        let format = match required(a.format, "format")?.as_str() {
            "jpeg" | "jpg" => Format::Jpeg,
            "webp" => Format::Webp,
            "png" => Format::Png,
            _ => return Err(Error::BadInput("bad format".into())),
        };
        let exported = export_photo(
            &self.app,
            &required(a.id, "id")?,
            a.version,
            ExportOptions {
                format,
                quality: a.quality.unwrap_or(95),
                max_side: a.max_side,
                strip_metadata: a.strip_metadata.unwrap_or(false),
            },
        )?;
        let overwrite = a.overwrite.unwrap_or(false);
        self.app
            .root
            .write_export(&target, &exported.bytes, overwrite)?;
        Ok(json!({"path":target,"version":exported.version,"mime":format.mime()}))
    }

    pub fn call(&self, name: &str, args: Value) -> CallToolResult {
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.execute(name, args)))
                .unwrap_or_else(|_| Err(Error::Codex("tool panicked".into())));
        match result {
            Ok(content) => CallToolResult::success(content),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e.to_string())]),
        }
    }
}

fn jpeg(image: &image::DynamicImage, max_side: Option<u32>) -> Result<ContentBlock> {
    let bytes = encode(image, Format::Jpeg, 85, max_side)?;
    Ok(ContentBlock::image(
        BASE64_STANDARD.encode(bytes),
        Format::Jpeg.mime(),
    ))
}

pub fn definitions() -> Vec<Tool> {
    let string = json!({"type":"string"});
    let integer = json!({"type":"integer","minimum":0});
    let fields = json!({
        "id":string, "prompt":string, "from":integer, "path":string,
        "reference":{"type":"boolean","description":"Keep the original in place, protected by a SHA-256 reference."},
        "ops":{"type":"object"}, "aspect":string, "mask_path":string,
        "engine":{"enum":["lama","codex","provider"]}, "hint":string,
        "mode":{"enum":["transparent","color","blur"]}, "color":string,
        "blur":integer, "version":integer, "format":{"enum":["jpeg","webp","png"]},
        "quality":{"type":"integer","minimum":1,"maximum":100},
        "max_side":integer, "out_path":string, "overwrite":{"type":"boolean"},
        "strip_metadata":{"type":"boolean","description":"Omit EXIF including GPS and camera data. The sRGB profile is retained."},
        "style_id":string, "ids":{"type":"array","items":string},
        "from_original":{"type":"boolean"}, "job_id":string,
        "action":{"enum":["pause","resume","cancel","approve","rollback","retry"]},
        "test_first":{"type":"boolean"},
        "preview":{"type":"boolean","description":"Include a JPEG of the resulting photo version"},
        "recipe":{"type":"object","required":["ops"],"properties":{
            "ops":{"type":"array","minItems":1,"maxItems":64,
                   "items":{"type":"object","required":["op"],"properties":{"op":string}}}
        }, "description":"Inline script recipe, e.g. {\"ops\":[{\"op\":\"adjust\",\"exposure\":0.2}]}. No external LUT files."},
        "frames":{"type":"array","minItems":1,"maxItems":review::MAX_FRAMES,
            "items":{"type":"object","required":["id"],"properties":{"id":string,"version":integer},"additionalProperties":false}},
        "columns":{"type":"integer","minimum":1,"maximum":review::MAX_COLUMNS},
        "name":string, "text":string, "from_photo":string
    });
    [
        ("list_photos","List photos and version trees","",""),
        ("show_photo","Show a photo and its branch history","id","id"),
        ("import_photo","Import an image from an absolute path","path reference","path"),
        ("edit_photo","Start an AI edit; poll job_status","id prompt from","id prompt"),
        ("render_preview","Return an inline JPEG of the selected or current version, max_side defaults to 1024","id version max_side","id"),
        ("contact_sheet","Return an inline JPEG grid of labeled frames in input order","frames columns","frames"),
        ("analyze_photo","Measure dimensions, luma histogram, EV correction, clipping percentages, RGB cast and sharpness","id version","id"),
        ("apply_recipe","Validate and apply ordered recipe ops locally to a new version","id recipe from preview","id recipe"),
        ("apply_tools","Apply manual controls or an ordered recipe object with an ops array","id ops from preview","id ops"),
        ("auto_adjust","Apply automatic adjustments","id from preview","id"),
        ("smart_crop","Apply a smart crop, aspect W:H","id aspect from preview","id aspect"),
        ("erase","Erase a full-size grayscale mask; poll job_status","id mask_path engine hint from","id mask_path engine"),
        ("remove_background","Replace or remove background; poll job_status","id mode color blur from","id mode"),
        ("export_photo","Export outside app root; absolute out_path; overwrite defaults false. EXIF may include GPS unless strip_metadata is true.","id version format quality max_side out_path overwrite strip_metadata","id format out_path"),
        ("list_styles","List available styles","",""),
        ("create_style","Supply one source. A recipe creates a ready local style. Text (one step per line) or from_photo creates a draft.","name text from_photo recipe","name"),
        ("compile_style","Start AI compilation and poll inspect_style. Replacing ready assets requires overwrite.","style_id overwrite","style_id"),
        ("inspect_style","Read style status, metadata and script recipe","style_id","style_id"),
        ("apply_style","Start a style batch. Set test_first for a sample review before approval. Poll job_status","style_id ids from_original test_first","style_id ids"),
        ("list_batches","List saved batches including interrupted work","",""),
        ("batch_control","Pause, resume, cancel, retry failed items, approve test results or roll back test versions","job_id action","job_id action"),
        ("job_status","Read job status, result and last 50 log lines. Set preview for a before/after sheet at sample review","job_id preview","job_id"),
    ].into_iter().map(|(name,description,keys,required)| {
        let properties: serde_json::Map<String,Value> = keys.split_whitespace().map(|key|(key.into(),fields[key].clone())).collect();
        let mut schema = json!({"type":"object","properties":properties,"required":required.split_whitespace().collect::<Vec<_>>(),"additionalProperties":false});
        if name == "render_preview" {
            schema["properties"]["max_side"] = json!({"type":"integer","minimum":1,"maximum":1600});
        }
        let mut tool = Tool::default();
        tool.name = name.into(); tool.description = Some(description.into());
        tool.input_schema = Arc::new(schema.as_object().unwrap().clone());
        tool
    }).collect()
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.server_info = Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
            .with_title("Lumo");
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info
    }
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<ListToolsResult, rmcp::ErrorData> {
        Ok(ListToolsResult {
            tools: definitions(),
            ..Default::default()
        })
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> std::result::Result<CallToolResponse, rmcp::ErrorData> {
        // Keep the stdio runtime responsive while decoding and rendering full-size photos.
        let server = self.clone();
        let slot = if matches!(
            request.name.as_ref(),
            "render_preview"
                | "contact_sheet"
                | "analyze_photo"
                | "apply_recipe"
                | "apply_style"
                | "apply_tools"
                | "auto_adjust"
                | "smart_crop"
                | "export_photo"
                | "import_photo"
        ) {
            Some(
                server
                    .app
                    .styles
                    .local_slots
                    .clone()
                    .acquire_owned()
                    .await
                    .map_err(|e| rmcp::ErrorData::internal_error(e.to_string(), None))?,
            )
        } else {
            None
        };
        let response = tokio::task::spawn_blocking(move || {
            let _slot = slot;
            server.call(
                &request.name,
                Value::Object(request.arguments.unwrap_or_default()),
            )
        })
        .await
        .map_err(|e| rmcp::ErrorData::internal_error(e.to_string(), None))?;
        Ok(response.into())
    }
}

pub async fn serve(app: App) -> Result<()> {
    let service = McpServer::new(app)
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| Error::Codex(e.to_string()))?;
    service
        .waiting()
        .await
        .map_err(|e| Error::Codex(e.to_string()))?;
    Ok(())
}
