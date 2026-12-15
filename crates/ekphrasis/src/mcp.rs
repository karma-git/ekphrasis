//! Stdio MCP: the same services as CLI and HTTP, with no deletion tool.
use crate::app::App;
use ek_core::{Error, Result};
use rmcp::{model::*, service::RequestContext, RoleServer, ServerHandler, ServiceExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{io::Write, path::PathBuf, sync::Arc};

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
    style_id: Option<String>,
    ids: Option<Vec<String>>,
    from_original: Option<bool>,
    job_id: Option<String>,
    action: Option<ek_styles::batches::Action>,
    test_first: Option<bool>,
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
fn photo_job(job: ek_core::jobs::JobRef, pid: &str) -> Result<Value> {
    let job = job.lock().unwrap();
    if job.status == ek_core::jobs::JobStatus::Error {
        return Err(Error::Codex(job.message.clone()));
    }
    Ok(json!({"job_id":format!("photo:{pid}")}))
}

impl McpServer {
    pub fn new(app: App) -> Self {
        Self { app }
    }

    fn execute(&self, name: &str, value: Value) -> Result<Value> {
        let a: Args = serde_json::from_value(value).map_err(|e| Error::BadInput(e.to_string()))?;
        let app = &self.app;
        match name {
            "list_photos" => Ok(json!(app.root.list_photos()?)),
            "list_styles" => Ok(json!(app.root.list_styles()?)),
            "show_photo" => Ok(json!(app.root.load_meta(&required(a.id, "id")?)?)),
            "import_photo" => {
                let path = absolute(required(a.path, "path")?)?;
                let id = app
                    .root
                    .import_upload(
                        std::fs::File::open(&path)?,
                        path.file_name().and_then(|s| s.to_str()),
                    )?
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
            "apply_tools" | "auto_adjust" | "smart_crop" => {
                use ek_imaging::{
                    ops::{parse_ops, Ops},
                    smart, tools,
                };
                let id = required(a.id, "id")?;
                let (meta, ops) = match name {
                    "apply_tools" => {
                        let ops = parse_ops(&required(a.ops, "ops")?)?;
                        (
                            tools::apply(&app.root, app.jobs.locks(), &id, a.from, &ops)?,
                            ops,
                        )
                    }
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
                let size = ek_masks::operations::source_size(&app.jobs, &id, a.from)?;
                let mask = ek_masks::editing::read_mask(&std::fs::read(path)?, size)?;
                let job = ek_masks::operations::start_erase(
                    &app.jobs,
                    Arc::clone(&app.segmenter),
                    Arc::clone(&app.runner),
                    &id,
                    ek_masks::operations::EraseSpec {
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
                let job = ek_masks::operations::start_background(
                    &app.jobs,
                    Arc::clone(&app.segmenter),
                    &id,
                    ek_masks::operations::BackgroundSpec {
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
                    Ok(json!({"status":status,"log":log,"result":batch}))
                } else {
                    Err(Error::BadInput("bad job_id".into()))
                }
            }
            _ => Err(Error::BadInput(format!("unknown tool: {name}"))),
        }
    }

    fn export(&self, a: Args) -> Result<Value> {
        use ek_imaging::{
            export::{encode, Format},
            tools::open_version,
        };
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
        let (_, version, image) = open_version(&self.app.root, &required(a.id, "id")?, a.version)?;
        let format = match required(a.format, "format")?.as_str() {
            "jpeg" | "jpg" => Format::Jpeg,
            "webp" => Format::Webp,
            "png" => Format::Png,
            _ => return Err(Error::BadInput("bad format".into())),
        };
        let bytes = encode(&image, format, a.quality.unwrap_or(95), a.max_side)?;
        let overwrite = a.overwrite.unwrap_or(false);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(overwrite)
            .truncate(overwrite)
            .create_new(!overwrite)
            .open(&target)?;
        file.write_all(&bytes)?;
        file.flush()?;
        Ok(json!({"path":target,"version":version.n,"mime":format.mime()}))
    }

    pub fn call(&self, name: &str, args: Value) -> CallToolResult {
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.execute(name, args)))
                .unwrap_or_else(|_| Err(Error::Codex("tool panicked".into())));
        match result {
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(e.to_string())]),
        }
    }
}

pub fn definitions() -> Vec<Tool> {
    let string = json!({"type":"string"});
    let integer = json!({"type":"integer","minimum":0});
    let mut fields = json!({"id":string,"prompt":string,"from":integer,"path":string,"ops":{"type":"object"},"aspect":string,"mask_path":string,"engine":{"enum":["lama","codex"]},"hint":string,"mode":{"enum":["transparent","color","blur"]},"color":string,"blur":integer,"version":integer,"format":{"enum":["jpeg","webp","png"]},"quality":{"type":"integer","minimum":1,"maximum":100},"max_side":integer,"out_path":string,"overwrite":{"type":"boolean"},"style_id":string,"ids":{"type":"array","items":{"type":"string"}},"from_original":{"type":"boolean"},"job_id":string});
    fields["action"] = json!({"enum":["pause","resume","cancel","approve","rollback","retry"]});
    fields["test_first"] = json!({"type":"boolean"});
    [
        ("list_photos","List photos and version trees","",""),
        ("show_photo","Show a photo and its branch history","id","id"),
        ("import_photo","Import an image from an absolute path","path","path"),
        ("edit_photo","Start a Codex edit; poll job_status","id prompt from","id prompt"),
        ("apply_tools","Apply local geometry and adjustments","id ops from","id ops"),
        ("auto_adjust","Apply automatic adjustments","id from","id"),
        ("smart_crop","Apply a smart crop, aspect W:H","id aspect from","id aspect"),
        ("erase","Erase a full-size grayscale mask; poll job_status","id mask_path engine hint from","id mask_path engine"),
        ("remove_background","Replace or remove background; poll job_status","id mode color blur from","id mode"),
        ("export_photo","Export outside app root; absolute out_path; overwrite defaults false","id version format quality max_side out_path overwrite","id format out_path"),
        ("list_styles","List available styles","",""),
        ("apply_style","Start a style batch. Set test_first for a sample review before approval. Poll job_status","style_id ids from_original test_first","style_id ids"),
        ("list_batches","List saved batches including interrupted work","",""),
        ("batch_control","Pause, resume, cancel, retry failed items, approve test results or roll back test versions","job_id action","job_id action"),
        ("job_status","Read job status, result and last 50 log lines","job_id","job_id"),
    ].into_iter().map(|(name,description,keys,required)| {
        let properties: serde_json::Map<String,Value> = keys.split_whitespace().map(|key|(key.into(),fields[key].clone())).collect();
        let schema = json!({"type":"object","properties":properties,"required":required.split_whitespace().collect::<Vec<_>>(),"additionalProperties":false});
        let mut tool = Tool::default();
        tool.name = name.into(); tool.description = Some(description.into());
        tool.input_schema = Arc::new(schema.as_object().unwrap().clone());
        tool
    }).collect()
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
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
        Ok(self
            .call(
                &request.name,
                Value::Object(request.arguments.unwrap_or_default()),
            )
            .into())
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
