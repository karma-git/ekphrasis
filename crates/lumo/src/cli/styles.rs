use super::{Out, StylesCmd};
use crate::app::App;
use lumo_core::{Error, Result};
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
async fn compile(app: &App, sid: &str) -> Result<lumo_core::meta::StyleMeta> {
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
        StylesCmd::ImportLut { path, name } => {
            let style = app.styles.import_lut(&path, name.as_deref())?;
            out.print(
                || format!("{}  {}", style.id, style.name),
                || serde_json::json!(style),
            );
        }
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
                if let Some(message) = &snapshot.queue_error {
                    return Err(Error::Image(format!("batch checkpoint failed: {message}")));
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

/// Codex runs the standalone renderer from the photo or style folder.
/// Reuse the library's model cache rather than downloading a copy per frame.
fn model_root(cwd: &std::path::Path) -> &std::path::Path {
    let Some(collection) = cwd.parent() else {
        return cwd;
    };
    let metadata = match collection.file_name().and_then(|s| s.to_str()) {
        Some("data") => "meta.json",
        Some("styles") => "style.meta.json",
        _ => return cwd,
    };
    if cwd.join(metadata).is_file() {
        collection.parent().unwrap_or(cwd)
    } else {
        cwd
    }
}

/// `lumo style-render`: run a recipe on one image, optionally report MAE to a reference.
pub fn render(
    out: &Out,
    root: Option<std::path::PathBuf>,
    recipe: &std::path::Path,
    input: &std::path::Path,
    output: &std::path::Path,
    compare: Option<&std::path::Path>,
) -> Result<()> {
    let recipe = lumo_imaging::recipe::Recipe::load(recipe)?;
    let image = lumo_imaging::preview::open_image(input)?;
    let root = match root {
        Some(dir) => lumo_core::store::Root::resolve(Some(dir))?,
        None => lumo_core::store::Root::new(model_root(&std::env::current_dir()?)),
    };
    let engine = lumo_masks::runtime::OrtSegmenter::new(root.clone());
    let result = recipe.apply_with_masks(&image, &|source, im| {
        lumo_masks::segment::recipe_mask(&engine, source, im)
    })?;
    if output.exists() && output.canonicalize()? == input.canonicalize()? {
        return Err(Error::BadInput("Choose another output file".into()));
    }
    let mut buffer = std::io::Cursor::new(Vec::new());
    result
        .write_to(&mut buffer, image::ImageFormat::Png)
        .map_err(|e| Error::Image(e.to_string()))?;
    root.write_export(output, buffer.get_ref(), true)?;
    let mae = match compare {
        Some(path) => {
            let reference = lumo_imaging::preview::open_image(path)?.to_rgb8();
            let rendered = result.to_rgb8();
            if reference.dimensions() == rendered.dimensions() {
                let sum: f64 = rendered
                    .as_raw()
                    .iter()
                    .zip(reference.as_raw())
                    .map(|(a, b)| f64::from(a.abs_diff(*b)))
                    .sum();
                Some(sum / rendered.as_raw().len().max(1) as f64)
            } else {
                None
            }
        }
        None => None,
    };
    out.print(
        || {
            let mut text = format!("{}×{}", result.width(), result.height());
            match (compare, mae) {
                (Some(_), Some(m)) => text.push_str(&format!("  MAE {m:.2}/255")),
                (Some(_), None) => text.push_str("  (reference size differs)"),
                _ => {}
            }
            text
        },
        || serde_json::json!({"width": result.width(), "height": result.height(), "mae": mae}),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumo_core::testing::{fixture_root, FIXTURE_PHOTOS, FIXTURE_STYLE};

    #[test]
    fn nested_renderers_share_the_library_model_folder() {
        let t = fixture_root();
        let base = t.path();
        for folder in [
            base.join("data").join(FIXTURE_PHOTOS[0]),
            base.join("styles").join(FIXTURE_STYLE),
        ] {
            assert_eq!(model_root(&folder), base);
        }
        let standalone = base.join("styles/other");
        assert_eq!(model_root(&standalone), standalone);
        assert_eq!(model_root(base), base);
    }
}
