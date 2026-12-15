use ek_codex::runner::{CodexRun, CodexRunner, Log, Request, RunFuture};
use ek_core::{
    store::Root,
    testing::{fixture_root, test_root, FIXTURE_PHOTOS, FIXTURE_STYLE},
};
use ekphrasis::{app::App, mcp::McpServer};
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
                thread_id: None,
                last_message: message,
                returncode: Some(0),
                started: SystemTime::now(),
                log: vec![],
            })
        })
    }
}
impl ek_masks::runtime::Segmenter for Fake {
    fn infer(
        &self,
        key: &str,
        _: &[ek_masks::runtime::TensorData],
        _: ek_masks::runtime::Log<'_>,
    ) -> ek_core::Result<ek_masks::runtime::TensorData> {
        let (shape, values) = if key == "lama" {
            (vec![1, 3, 512, 512], vec![0.5; 3 * 512 * 512])
        } else {
            (
                vec![1, 1, 8, 8],
                (0..64).map(|i| if i % 8 > 2 { 1.0 } else { 0.0 }).collect(),
            )
        };
        Ok(ek_masks::runtime::TensorData { shape, values })
    }
}
fn payload(result: rmcp::model::CallToolResult) -> Value {
    assert_ne!(result.is_error, Some(true), "{result:?}");
    let value = serde_json::to_value(result).unwrap();
    serde_json::from_str(value["content"][0]["text"].as_str().unwrap()).unwrap()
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
    let tools = client.list_all_tools().await.unwrap();
    for name in ["apply_style", "list_batches", "batch_control", "job_status"] {
        assert!(tools.iter().any(|t| t.name == name));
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
    payload(call("apply_tools", json!({"id":id,"ops":{"flip_h":true}})).await);
    payload(call("auto_adjust", json!({"id":id})).await);
    payload(call("smart_crop", json!({"id":id,"aspect":"1:1"})).await);
    let edit = payload(call("edit_photo", json!({"id":id,"prompt":"make warm","from":0})).await);
    let status = wait(edit).await;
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
    let batches = payload(server.call("list_batches", json!({})));
    assert_eq!(batches[0]["job_id"], job["job_id"]);
    payload(server.call(
        "batch_control",
        json!({"job_id":job["job_id"], "action":"approve"}),
    ));
    assert_eq!(wait(server).await["status"], "done");
}
