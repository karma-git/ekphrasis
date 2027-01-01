use base64::prelude::*;
use lumo::{app::App, mcp::McpServer};
use lumo_codex::runner::{CodexRun, CodexRunner, Log, Request, RunFuture};
use lumo_core::{
    store::Root,
    testing::{fixture_root, test_root, FIXTURE_PHOTOS, FIXTURE_STYLE},
};
use rmcp::{model::CallToolRequestParams, ServiceExt};
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio_util::sync::CancellationToken;

struct Fake;
impl CodexRunner for Fake {
    fn run<'a>(&'a self, r: Request, _: CancellationToken, log: Option<Log>) -> RunFuture<'a> {
        Box::pin(async move {
            if let Some(log) = log {
                for i in 0..70 {
                    log(&format!("line {i}"));
                }
            }
            let message = if r.sandbox == "read-only" {
                r#"{"score":9,"reason":"ok"}"#.into()
            } else if r.workdir.join("style.meta.json").is_file() {
                std::fs::write(
                    r.workdir.join("style.json"),
                    r#"{"kind":"generative","summary":"Compiled"}"#,
                )
                .unwrap();
                "Compiled".into()
            } else {
                let out = r
                    .prompt
                    .split("save it as `")
                    .nth(1)
                    .unwrap()
                    .split('`')
                    .next()
                    .unwrap();
                image::open(&r.images[0])
                    .unwrap()
                    .save_with_format(r.workdir.join(out), image::ImageFormat::Png)
                    .unwrap();
                "Edited".into()
            };
            Ok(CodexRun {
                recipe: None,
                thread_id: None,
                last_message: message,
                returncode: Some(0),
                started: SystemTime::now(),
                log: vec![],
            })
        })
    }
}
impl lumo_masks::runtime::Segmenter for Fake {
    fn infer(
        &self,
        key: &str,
        _: &[lumo_masks::runtime::TensorData],
        _: lumo_masks::runtime::Log<'_>,
    ) -> lumo_core::Result<lumo_masks::runtime::TensorData> {
        let (shape, values) = if key == "lama" {
            (vec![1, 3, 512, 512], vec![0.5; 3 * 512 * 512])
        } else {
            (
                vec![1, 1, 8, 8],
                (0..64).map(|i| if i % 8 > 2 { 1.0 } else { 0.0 }).collect(),
            )
        };
        Ok(lumo_masks::runtime::TensorData { shape, values })
    }
}
fn payload(result: rmcp::model::CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "{result:?}");
    let value = serde_json::to_value(result).unwrap();
    serde_json::from_str(value["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn jpeg(result: &rmcp::model::CallToolResult) -> image::DynamicImage {
    let v = serde_json::to_value(result).unwrap();
    let image = &v["content"][1];
    assert_eq!(image["type"], "image", "{result:?}");
    assert_eq!(image["mimeType"], "image/jpeg");
    let bytes = BASE64_STANDARD
        .decode(image["data"].as_str().unwrap())
        .unwrap();
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).unwrap()
}

#[test]
fn photo_list_contract_matches_gallery_and_mcp() {
    let library = fixture_root();
    let root = Root::new(library.path());
    // The selection can be on a different branch from the latest edit.
    let mut branched = root.load_meta(FIXTURE_PHOTOS[0]).unwrap();
    branched.current = 2;
    // Break import-time ties by ID, independent of filesystem traversal order.
    branched.created = root.load_meta(FIXTURE_PHOTOS[2]).unwrap().created;
    root.save_meta(&branched).unwrap();
    let gallery = root.list_photos().unwrap();
    assert_eq!(
        gallery
            .iter()
            .map(|m| (m.id.as_str(), m.current))
            .collect::<Vec<_>>(),
        [
            ("9a8b7c6d5e4f", 1),
            ("a1b2c3d4e5f6", 2),
            ("0f1e2d3c4b5a", 1)
        ]
    );

    let output = assert_cmd::Command::cargo_bin("lumo")
        .unwrap()
        .arg("--root")
        .arg(library.path())
        .args(["photos", "list", "--json"])
        .assert()
        .success();
    let cli: Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    let schema = serde_json::from_str(include_str!(
        "../../../docs/schemas/photos-list.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    validator.validate(&cli).unwrap();
    assert_eq!(cli.as_array().unwrap().len(), gallery.len());
    for (row, photo) in cli.as_array().unwrap().iter().zip(&gallery) {
        assert_eq!(row["id"], photo.id);
        assert_eq!(row["current"], photo.current);
        assert_eq!(row["versions"], photo.versions.len());
        assert_eq!(row["name"], photo.name);
        assert_eq!(row["size"], json!(photo.size));
        assert_eq!(row["created"], photo.created);
    }

    let app = App::with_dependencies(root, Arc::new(Fake), Arc::new(Fake)).unwrap();
    let mcp = payload(McpServer::new(app).call("list_photos", json!({})));
    assert_eq!(mcp, json!(gallery));
    assert!(
        !validator.is_valid(&mcp),
        "MCP returns version trees, not counts"
    );
}

#[tokio::test]
async fn tools_through_rmcp_and_failed_calls_preserve_files() {
    let root = fixture_root();
    let output = test_root();
    let app =
        App::with_dependencies(Root::new(root.path()), Arc::new(Fake), Arc::new(Fake)).unwrap();
    let server = McpServer::new(app.clone());
    let (server_io, client_io) = tokio::io::duplex(65536);
    let server_task = tokio::spawn(async move {
        server
            .serve(server_io)
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap();
    });
    let client = ().serve(client_io).await.unwrap();
    let peer = client.peer_info().unwrap();
    let identity = peer.server_info.as_ref().unwrap();
    assert_eq!(identity.name, "lumo");
    assert_eq!(identity.version, env!("CARGO_PKG_VERSION"));
    let tools = client.list_all_tools().await.unwrap();
    for name in [
        "render_preview",
        "analyze_photo",
        "contact_sheet",
        "apply_recipe",
        "create_style",
        "compile_style",
        "inspect_style",
        "apply_style",
        "batch_control",
        "list_batches",
        "job_status",
    ] {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        assert_eq!(tool.input_schema["additionalProperties"], false);
        for field in tool.input_schema["required"].as_array().unwrap() {
            assert!(tool.input_schema["properties"][field.as_str().unwrap()].is_object());
        }
    }
    assert!(!tools.iter().any(|t| t.name.contains("delete")));
    let call = |name: &'static str, args: Value| {
        let client = &client;
        async move {
            client
                .call_tool(
                    CallToolRequestParams::new(name)
                        .with_arguments(args.as_object().unwrap().clone()),
                )
                .await
                .unwrap()
        }
    };
    let wait = |job: Value| {
        let call = &call;
        async move {
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let status = payload(call("job_status", json!({"job_id":job["job_id"]})).await);
                    if status["status"] != "running" {
                        assert_eq!(status["status"], "done", "{status}");
                        assert!(status["log"].as_array().unwrap().len() <= 50);
                        return status;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap()
        }
    };
    let id = FIXTURE_PHOTOS[0];
    payload(call("list_photos", json!({})).await);
    payload(call("show_photo", json!({"id":id})).await);
    let source = root.path().join("data").join(id).join("v0.jpg");
    let imported = payload(call("import_photo", json!({"path":source})).await);
    assert!(app.root.load_meta(imported["id"].as_str().unwrap()).is_ok());
    let before = app.root.load_meta(id).unwrap();
    let preview = call("render_preview", json!({"id":id,"version":0,"max_side":16})).await;
    let thumb = jpeg(&preview);
    assert!(thumb.width().max(thumb.height()) <= 16);
    assert_eq!(payload(preview)["version"], 0);
    let diagnostics = payload(call("analyze_photo", json!({"id":id,"version":0})).await);
    assert_eq!(
        diagnostics["width"],
        image::image_dimensions(&source).unwrap().0
    );
    assert_eq!(diagnostics["histogram"].as_array().unwrap().len(), 16);
    assert!(diagnostics["sharpness"].is_number());
    let sheet = call(
        "contact_sheet",
        json!({"frames":[{"id":id,"version":0},{"id":id}],"columns":2}),
    )
    .await;
    assert!(jpeg(&sheet).width() > jpeg(&sheet).height());
    assert_eq!(payload(sheet)["frames"][1]["version"], before.current);
    for (name, args) in [
        ("render_preview", json!({"id":id,"max_side":0})),
        ("render_preview", json!({"id":id,"max_side":1601})),
        ("contact_sheet", json!({"frames":[{"id":id,"version":999}]})),
        ("contact_sheet", json!({"frames":[]})),
        (
            "apply_recipe",
            json!({"id":id,"recipe":{"ops":[{"op":"invalid"}]}}),
        ),
        (
            "apply_recipe",
            json!({"id":id,"recipe":{"ops":[{"op":"lut","file":"x.cube"}]}}),
        ),
        (
            "create_style",
            json!({"name":"Film","text":"warm","from_photo":id}),
        ),
    ] {
        assert_eq!(call(name, args).await.is_error, Some(true), "{name}");
    }
    assert_eq!(app.root.load_meta(id).unwrap(), before);
    let recipe = json!({"ops":[{"op":"bw"},{"op":"rotate","degrees":90}]});
    let edit = call(
        "apply_recipe",
        json!({"id":id,"from":0,"recipe":recipe,"preview":true}),
    )
    .await;
    let edited = jpeg(&edit);
    let (w, h) = image::image_dimensions(&source).unwrap();
    assert_eq!((edited.width(), edited.height()), (h, w));
    let meta = payload(edit);
    let version = meta["photo"]["versions"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(version["parent"], 0);
    assert_eq!(version["recipe"]["ops"], recipe["ops"]);
    let local = payload(call("create_style", json!({"name":"BW","recipe":recipe})).await);
    assert_eq!(local["status"], "ready");
    assert_eq!(local["kind"], "script");
    let style_id = json!({"style_id":local["id"]});
    assert_eq!(
        call("compile_style", style_id.clone()).await.is_error,
        Some(true)
    );
    let inspected = payload(call("inspect_style", style_id).await);
    assert_eq!(inspected["recipe"]["ops"], recipe["ops"]);
    let draft = payload(
        call(
            "create_style",
            json!({"name":"Warm","text":"warm the light"}),
        )
        .await,
    );
    assert_eq!(draft["status"], "draft");
    let style_id = json!({"style_id":draft["id"]});
    {
        let _guard = app.styles.read_lock(draft["id"].as_str().unwrap()).unwrap();
        assert_eq!(
            call("compile_style", style_id.clone()).await.is_error,
            Some(true)
        );
        assert_eq!(
            payload(call("inspect_style", style_id.clone()).await)["status"],
            "draft"
        );
    }
    assert_eq!(
        payload(call("compile_style", style_id.clone()).await)["status"],
        "compiling"
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let style = payload(call("inspect_style", style_id.clone()).await);
            if style["status"] != "compiling" {
                assert_eq!(style["status"], "ready");
                assert_eq!(style["summary"], "Compiled");
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let manual = call(
        "apply_tools",
        json!({"id":id,"ops":{"flip_h":true},"preview":true}),
    )
    .await;
    jpeg(&manual);
    payload(manual);
    let scoped = payload(
        call(
            "apply_tools",
            json!({"id":id,"ops":{"ops":[{"op":"bw","mask":"subject"}]}}),
        )
        .await,
    );
    let current = scoped["photo"]["current"].as_u64().unwrap() as usize;
    assert_eq!(
        scoped["photo"]["versions"][current]["recipe"]["ops"][0]["mask"],
        "subject"
    );
    payload(call("auto_adjust", json!({"id":id})).await);
    payload(call("smart_crop", json!({"id":id,"aspect":"1:1"})).await);
    let edit = payload(call("edit_photo", json!({"id":id,"prompt":"make warm","from":0})).await);
    let status = wait(edit.clone()).await;
    let edited_preview = call(
        "job_status",
        json!({"job_id":edit["job_id"],"preview":true}),
    )
    .await;
    jpeg(&edited_preview);
    assert_eq!(status["log"].as_array().unwrap().len(), 50);
    let (w, h) = image::image_dimensions(source).unwrap();
    let mask = output.path().join("mask.png");
    image::GrayImage::from_pixel(w, h, image::Luma([255]))
        .save(&mask)
        .unwrap();
    wait(payload(
        call(
            "erase",
            json!({"id":id,"mask_path":mask,"engine":"lama","from":0}),
        )
        .await,
    ))
    .await;
    wait(payload(
        call(
            "remove_background",
            json!({"id":id,"mode":"transparent","from":0}),
        )
        .await,
    ))
    .await;
    payload(call("list_styles", json!({})).await);
    wait(payload(
        call(
            "apply_style",
            json!({"style_id":FIXTURE_STYLE,"ids":[id],"from_original":true}),
        )
        .await,
    ))
    .await;
    let out = output.path().join("export.png");
    payload(
        call(
            "export_photo",
            json!({"id":id,"format":"png","out_path":out}),
        )
        .await,
    );
    let before = std::fs::read(&out).unwrap();
    assert_eq!(
        call(
            "export_photo",
            json!({"id":id,"format":"png","out_path":out})
        )
        .await
        .is_error,
        Some(true)
    );
    assert_eq!(std::fs::read(&out).unwrap(), before);
    payload(
        call(
            "export_photo",
            json!({"id":id,"format":"jpeg","out_path":out,"overwrite":true}),
        )
        .await,
    );
    for (name, args) in [
        ("import_photo", json!({"path":"relative.png"})),
        (
            "export_photo",
            json!({"id":id,"format":"png","out_path":"relative.png"}),
        ),
        (
            "export_photo",
            json!({"id":id,"format":"png","out_path":root.path().join("data").join(id).join("v0.jpg"),"overwrite":true}),
        ),
        ("smart_crop", json!({"id":id,"aspect":"1:0"})),
        ("job_status", json!({"job_id":"bad"})),
        ("show_photo", json!({"id":"../bad"})),
    ] {
        assert_eq!(call(name, args).await.is_error, Some(true), "{name}");
    }
    client.cancel().await.unwrap();
    server_task.await.unwrap();
}

#[test]
fn referenced_import_renders_a_preview_and_rejects_overwrite_from_any_photo() {
    let root = fixture_root();
    let source = test_root();
    let app =
        App::with_dependencies(Root::new(root.path()), Arc::new(Fake), Arc::new(Fake)).unwrap();
    let path = source.path().join("original.jpg");
    let pid = FIXTURE_PHOTOS[0];
    let bytes = std::fs::read(app.root.photo_dir(pid).unwrap().join("v0.jpg")).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let server = McpServer::new(app);
    let imported = payload(server.call("import_photo", json!({"path":path, "reference":true})));
    let preview = server.call("render_preview", json!({"id":imported["id"]}));
    assert!(jpeg(&preview).width() > 0);
    let response = server.call(
        "export_photo",
        json!({"id":pid,"format":"png","out_path":path,"overwrite":true}),
    );
    assert_eq!(response.is_error, Some(true));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn export_photo_strips_exif_on_request() {
    use image::{ImageDecoder, ImageReader};
    let root = fixture_root();
    let output = test_root();
    let app =
        App::with_dependencies(Root::new(root.path()), Arc::new(Fake), Arc::new(Fake)).unwrap();
    let pid = FIXTURE_PHOTOS[0];
    let exif = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0";
    std::fs::write(app.root.photo_dir(pid).unwrap().join("v0.exif"), exif).unwrap();
    let server = McpServer::new(app);
    for strip in [false, true] {
        let path = output.path().join(format!("photo-{strip}.png"));
        let mut args = json!({"id": pid, "format": "png", "out_path": path});
        if strip {
            args["strip_metadata"] = json!(true);
        }
        payload(server.call("export_photo", args));
        let mut decoder = ImageReader::open(path).unwrap().into_decoder().unwrap();
        assert_eq!(
            decoder.exif_metadata().unwrap(),
            (!strip).then(|| exif.to_vec())
        );
        assert!(decoder.icc_profile().unwrap().is_some());
    }
}

#[tokio::test]
async fn mcp_can_review_and_control_saved_batches_after_restart() {
    let root = fixture_root();
    let open = || {
        McpServer::new(
            App::with_dependencies(Root::new(root.path()), Arc::new(Fake), Arc::new(Fake)).unwrap(),
        )
    };
    let server = open();
    let job = payload(server.call(
        "apply_style",
        json!({
            "style_id":FIXTURE_STYLE, "ids":FIXTURE_PHOTOS, "test_first":true
        }),
    ));
    let wait = |server: McpServer| {
        let job = job.clone();
        async move {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let result = payload(server.call("job_status", job.clone()));
                    if result["status"] != "running" {
                        return result;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap()
        }
    };
    let review = wait(server).await;
    assert_eq!(review["status"], "review");
    assert_eq!(review["result"]["items"][0]["sample"], true);
    let server = open();
    let preview = server.call(
        "job_status",
        json!({"job_id":job["job_id"], "preview":true}),
    );
    let sheet = jpeg(&preview);
    assert_eq!((sheet.width(), sheet.height()), (640, 248 * 3));
    let batches = payload(server.call("list_batches", json!({})));
    assert_eq!(batches[0]["job_id"], job["job_id"]);
    payload(server.call(
        "batch_control",
        json!({"job_id":job["job_id"], "action":"approve"}),
    ));
    assert_eq!(wait(server).await["status"], "done");
}
