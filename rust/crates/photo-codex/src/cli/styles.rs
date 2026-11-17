use super::{Out, StylesCmd};
use crate::app::App;
use pc_core::{Error, Result};
use tokio_util::sync::CancellationToken;

fn emit(app: &App, sid: &str, printed: &mut usize) {
    let lines = app.styles.log_lines(sid);
    if lines.len() < *printed {
        *printed = 0;
    }
    for line in &lines[*printed..] {
        eprintln!("{line}");
    }
    *printed = lines.len();
}
async fn compile(app: &App, sid: &str) -> Result<pc_core::meta::StyleMeta> {
    let (service, id) = (app.styles.clone(), sid.to_owned());
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    let mut task = tokio::spawn(async move { service.compile(&id, signal).await });
    let mut printed = 0;
    let mut interrupted = false;
    loop {
        emit(app, sid, &mut printed);
        tokio::select! {
            result=&mut task=>{emit(app,sid,&mut printed);return result.map_err(|e|Error::Codex(e.to_string()))?;},
            _=tokio::time::sleep(std::time::Duration::from_millis(40))=>{},
            result=tokio::signal::ctrl_c(),if !interrupted=>{result?;interrupted=true;cancel.cancel();}
        }
    }
}

pub async fn run(app: &App, out: &Out, command: StylesCmd) -> Result<()> {
    match command {
        StylesCmd::List => {
            let styles = app.root.list_styles()?;
            out.print(
                || {
                    styles
                        .iter()
                        .map(|s| {
                            format!(
                                "{}  {}  {}  {}",
                                s.id,
                                s.status,
                                s.kind.as_deref().unwrap_or("—"),
                                s.name
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
                || serde_json::json!(styles),
            );
        }
        StylesCmd::Show { sid } => {
            let style = app.root.load_style(&sid)?;
            out.print(
                || {
                    format!(
                        "{}  {}\n{}",
                        style.name,
                        style.kind.as_deref().unwrap_or("—"),
                        style.brief
                    )
                },
                || serde_json::json!(style),
            );
        }
        StylesCmd::Create {
            name,
            from_photo,
            text,
        } => {
            let style = if let Some(pid) = from_photo {
                app.styles.create_photo(&name, &pid)?
            } else if let Some(path) = text {
                app.styles
                    .create_text(&name, &std::fs::read_to_string(path)?)?
            } else {
                return Err(Error::BadInput("--from-photo or --text is required".into()));
            };
            let style = compile(app, &style.id).await?;
            out.print(
                || format!("{}  {}", style.id, style.name),
                || serde_json::json!(style),
            );
        }
        StylesCmd::Compile { sid } => {
            let style = compile(app, &sid).await?;
            out.print(
                || format!("{}  {}", style.id, style.kind.as_deref().unwrap_or("—")),
                || serde_json::json!(style),
            );
        }
        StylesCmd::Apply {
            sid,
            ids,
            from_original,
        } => {
            if ids.is_empty() {
                return Err(Error::BadInput("at least one photo is required".into()));
            }
            let batch = app.batches.start(&sid, &ids, from_original)?;
            let mut printed = Vec::<usize>::new();
            let mut interrupted = false;
            loop {
                let snapshot = batch.lock().unwrap().clone();
                printed.resize(snapshot.items.len(), 0);
                for (i, item) in snapshot.items.iter().enumerate() {
                    for line in &item.log[printed[i]..] {
                        eprintln!("{}: {line}", item.pid);
                    }
                    printed[i] = item.log.len();
                }
                if snapshot.done {
                    if interrupted {
                        return Err(Error::Cancelled("Отменено".into()));
                    }
                    if snapshot.items.iter().any(|i| i.status == "error") {
                        return Err(Error::Image("batch contains failed photos".into()));
                    }
                    out.print(
                        || {
                            snapshot
                                .items
                                .iter()
                                .map(|i| format!("{}  {}  {}", i.pid, i.status, i.message))
                                .collect::<Vec<_>>()
                                .join("\n")
                        },
                        || serde_json::json!(snapshot),
                    );
                    break;
                }
                tokio::select! {_=tokio::time::sleep(std::time::Duration::from_millis(40))=>{},result=tokio::signal::ctrl_c(),if !interrupted=>{result?;interrupted=true;app.batches.cancel(&snapshot.id);}}
            }
        }
    }
    Ok(())
}
