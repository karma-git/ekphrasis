#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lumo_codex::runner::{
    edit_prompt, finish_edit, CodexRun, CodexRunner, Log, ProcessRunner, Request,
};
use lumo_core::testing::{fixture_root, test_root, TestRoot};
use tokio_util::sync::CancellationToken;

fn fake(t: &TestRoot, body: &str) -> ProcessRunner {
    let path = t.path().join("fake-codex");
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ProcessRunner {
        executable: path,
        timeout: Duration::from_secs(3),
    }
}

fn request(t: &TestRoot) -> Request {
    Request::new(t.path(), "сделай цвет {history}".into(), Vec::new())
}

#[tokio::test]
async fn jsonl_images_arguments_prompt_and_environment() {
    let t = fixture_root();
    let runner = fake(
        &t,
        r#"
if [ "${OPENAI_API_KEY+x}" = x ]; then exit 42; fi
if [ "${LUMO_COMPATIBLE_API_KEY+x}${EKPHRASIS_COMPATIBLE_API_KEY+x}" != "" ]; then exit 42; fi
/bin/cat > prompt.txt
printf '%s\n' "$@" > args.txt
/bin/cp data/a1b2c3d4e5f6/v1.png result.png
echo 'Reading stdin'
echo '{"type":"thread.started","thread_id":"fake-thread"}'
echo '{"type":"item.started","item":{"type":"command_execution","command":"test command"}}'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"Готово"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":3}}'
echo 'stderr note' >&2
"#,
    );
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&logs);
    let log: Log = Arc::new(move |line| sink.lock().unwrap().push(line.into()));
    let mut req = request(&t);
    req.model = Some("test-model".into());
    req.images.push(t.path().join("data/a1b2c3d4e5f6/v1.png"));
    let run = runner
        .run(req.clone(), CancellationToken::new(), Some(log))
        .await
        .unwrap();
    assert_eq!(run.thread_id.as_deref(), Some("fake-thread"));
    assert_eq!(run.last_message, "Готово");
    assert_eq!(run.returncode, Some(0));
    assert_eq!(
        std::fs::read_to_string(t.path().join("prompt.txt")).unwrap(),
        req.prompt
    );
    let args = std::fs::read_to_string(t.path().join("args.txt")).unwrap();
    assert!(args.contains("exec\n--json\n"));
    assert!(args.contains("-m\ntest-model\n-\n-i\n"));
    assert!(run.log.iter().any(|s| s == "⚙ test command"));
    assert!(run.log.iter().any(|s| s == "✓ done (10 in / 3 out tokens)"));
    assert!(!run.log.iter().any(|s| s.starts_with("Reading")));
    assert_eq!(&*logs.lock().unwrap(), &run.log);
    assert!(finish_edit(&run, t.path(), "result.png", None, None).is_ok());
}

#[tokio::test]
async fn failure_missing_executable_and_invalid_image() {
    let t = test_root();
    let runner = fake(&t, "/bin/cat >/dev/null\necho broken >result.png\nexit 7");
    let run = runner
        .run(request(&t), CancellationToken::new(), None)
        .await
        .unwrap();
    assert_eq!(run.returncode, Some(7));
    assert!(finish_edit(&run, t.path(), "result.png", None, None).is_err());
    let success = CodexRun {
        returncode: Some(0),
        ..run
    };
    assert!(finish_edit(&success, t.path(), "result.png", None, None).is_err());
    let missing = ProcessRunner {
        executable: t.path().join("missing"),
        ..runner
    };
    let err = missing
        .run(request(&t), CancellationToken::new(), None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("codex CLI not found on PATH"));
}

#[tokio::test]
async fn cancellation_and_timeout_kill_descendants() {
    for cancelled in [false, true] {
        let t = test_root();
        let mut runner = fake(
            &t,
            "/bin/cat >/dev/null\n(/bin/sleep 1; echo alive >leaked) &\nwait",
        );
        runner.timeout = Duration::from_millis(if cancelled { 3000 } else { 50 });
        let token = CancellationToken::new();
        let cancel = token.clone();
        let cancellation = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if cancelled {
                cancel.cancel();
            }
        });
        let err = runner.run(request(&t), token, None).await.unwrap_err();
        assert!(err.to_string().contains(if cancelled {
            "Отменено"
        } else {
            "timed out"
        }));
        cancellation.await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(!t.path().join("leaked").exists());
    }
}

#[test]
fn fallback_is_fresh_and_uses_thread_directory() {
    let t = fixture_root();
    let dir = t.path().join("generated");
    std::fs::create_dir_all(dir.join("thread")).unwrap();
    let image = dir.join("thread/image.png");
    std::fs::copy(t.path().join("data/a1b2c3d4e5f6/v1.png"), &image).unwrap();
    // Filesystem timestamps can be coarser than the system clock. Exercise
    // both sides of the freshness boundary with the recorded timestamp.
    let modified = image.metadata().unwrap().modified().unwrap();
    let run = CodexRun {
        recipe: None,
        thread_id: Some("thread".into()),
        last_message: "".into(),
        returncode: Some(0),
        started: modified,
        log: vec![],
    };
    assert!(finish_edit(&run, t.path(), "out.png", Some(&dir), None).is_ok());
    let future = CodexRun {
        started: modified + Duration::from_secs(1),
        ..run
    };
    assert!(finish_edit(&future, t.path(), "missing.png", Some(&dir), None).is_err());
    assert!(finish_edit(&future, t.path(), "../outside.png", Some(&dir), None).is_err());
}

#[test]
fn prompt_limits_history_and_uses_recipes_instead_of_code() {
    let history: Vec<_> = (0..12).map(|i| format!("edit-{i}")).collect();
    let prompt = edit_prompt("src.png", "out.png", "keep {src}", &history, None);
    assert!(prompt.contains("User request:\nkeep {src}"));
    assert!(!prompt.contains("- edit-3\n"));
    assert!(prompt.contains("- edit-4\n"));
    assert!(prompt.contains("recipe renderer is unavailable"));
    let prompt = edit_prompt("s.png", "o.png", "r", &[], Some(Path::new("/bin/lumo")));
    assert!(!prompt.contains("unavailable"));
    assert!(prompt.contains("`/bin/lumo style-render _recipe.json s.png o.png`"));
    assert!(prompt.contains(r#"{"op":"straighten""#));
    assert!(prompt.contains(r#"{"ops": [ ... ]}"#));
    assert!(!prompt.to_lowercase().contains("pillow"));
}

#[test]
fn edit_prompt_treats_the_renderer_path_as_a_single_argument() {
    let path = "/Sam's $Photos/Lumo.app/Contents/MacOS/lumo";
    let prompt = edit_prompt("s.png", "o.png", "r", &[], Some(Path::new(path)));
    let command = prompt
        .split('`')
        .find(|s| s.contains(" style-render "))
        .unwrap();
    assert_eq!(
        shlex::split(command).unwrap(),
        [path, "style-render", "_recipe.json", "s.png", "o.png"]
    );
}
