//! `photos list | import | show | delete`.

use std::fs::File;
use std::io::BufReader;

use lumo_core::meta::PhotoMeta;
use serde_json::json;

use super::{Out, PhotosCmd};
use crate::app::App;

pub fn summary(m: &PhotoMeta) -> serde_json::Value {
    json!({
        "id": m.id,
        "name": m.name,
        "versions": m.versions.len(),
        "current": m.current,
        "size": m.size,
        "created": m.created,
    })
}

pub fn run(app: &App, out: &Out, cmd: PhotosCmd) -> lumo_core::Result<()> {
    match cmd {
        PhotosCmd::List => {
            let photos = app.root.list_photos()?;
            out.print(
                || {
                    photos
                        .iter()
                        .map(|m| {
                            format!(
                                "{}  v{}/{}  {}",
                                m.id,
                                m.current,
                                m.versions.len() - 1,
                                m.name
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
                || photos.iter().map(summary).collect(),
            );
        }
        PhotosCmd::Relink { id, path } => {
            let meta = app.root.relink(app.jobs.locks(), &id, &path)?;
            out.print(|| format!("✓ {id}  {}", path.display()), || json!(meta));
        }
        PhotosCmd::Import { files, reference } => {
            let mut results = Vec::new();
            for path in &files {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if reference {
                    results.push(lumo::service::reference_photo(app, path)?);
                    continue;
                }
                let reader = BufReader::new(File::open(path)?);
                results.extend(app.root.import_uploads([(name.as_str(), reader)])?);
            }
            out.print(
                || {
                    results
                        .iter()
                        .map(|r| match &r.photo_id {
                            Some(id) => format!("✓ {}  {}", id, r.name),
                            None => format!("✖ {}  Не удалось открыть изображение", r.name),
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                },
                || json!(results),
            );
            if results.iter().all(|r| r.photo_id.is_none()) {
                return Err(lumo_core::Error::BadInput(
                    "ни один файл не загружен".into(),
                ));
            }
        }
        PhotosCmd::Show { id } => {
            let meta = app.root.load_meta(&id)?;
            out.print(
                || {
                    let mut lines = vec![format!(
                        "{}  {}  {}×{}",
                        meta.id, meta.name, meta.size.0, meta.size.1
                    )];
                    if let Some(path) = meta.extra.get("reference").and_then(|r| r["path"].as_str())
                    {
                        lines.push(format!("Reference: {path}"));
                        if !std::path::Path::new(path).is_file() {
                            lines.push(format!("Missing original. Use photos relink {id} <path>"));
                        }
                    }
                    for v in &meta.versions {
                        let mark = if v.n == meta.current { "*" } else { " " };
                        let parent = v.parent.map_or("—".into(), |p| format!("v{p}"));
                        let prompt = v.prompt.as_deref().unwrap_or("");
                        lines.push(format!(
                            "{mark} v{} ← {parent}  {}  {}",
                            v.n, v.file, prompt
                        ));
                    }
                    lines.join("\n")
                },
                || json!(meta),
            );
        }
        PhotosCmd::Delete { id } => {
            app.jobs.delete(&id)?;
            out.print(|| format!("удалено {id}"), || json!({ "deleted": id }));
        }
    }
    Ok(())
}
