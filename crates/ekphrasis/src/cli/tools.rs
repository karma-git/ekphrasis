use ek_core::{Error, Result};
use ek_imaging::ops::Ops;
use ek_imaging::{export, smart, tools};
use serde_json::json;
use std::io::Write;

use super::{ExportArgs, Format, Out, ToolsCmd};
use crate::app::App;

pub fn run(app: &App, out: &Out, cmd: ToolsCmd) -> Result<()> {
    match cmd {
        ToolsCmd::Rerender { id, version, ops } => {
            let replacement = ops.as_deref().map(serde_json::from_str).transpose()?;
            let meta = ekphrasis::service::apply_recipe(
                app,
                &id,
                tools::RecipeEdit::Replay {
                    version,
                    replacement: replacement.as_ref(),
                },
            )?;
            out.print(|| format!("{} v{}", id, meta.current), || json!(meta));
        }
        ToolsCmd::Apply { id, ops, from } => {
            let raw = if ops.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&ops)?
            };
            let (meta, _) = ekphrasis::service::apply_operations(app, &id, from, &raw)?;
            let version = ek_core::store::current_version(&meta)?;
            out.print(
                || {
                    format!(
                        "{} v{}: {}",
                        id,
                        version.n,
                        version.prompt.as_deref().unwrap_or("Без изменений")
                    )
                },
                || json!(meta),
            );
        }
        ToolsCmd::Auto { id, from } => {
            let (meta, ops) =
                tools::apply_generated(&app.root, app.jobs.locks(), &id, from, |im| Ops {
                    adj: smart::auto_adjust(im),
                    ..Ops::default()
                })?;
            out.print(
                || format!("{} v{}", id, meta.current),
                || json!({"photo":meta,"adj":ops.adj.to_json()}),
            );
        }
        ToolsCmd::Smartcrop { id, aspect, from } => {
            let (w, h) = aspect
                .split_once(':')
                .ok_or_else(|| Error::BadInput("aspect must be W:H, e.g. 4:5".into()))?;
            let parse = |n: &str| {
                n.parse::<f64>()
                    .map_err(|_| Error::BadInput("bad aspect".into()))
            };
            let (w, h) = (parse(w)?, parse(h)?);
            let aspect = w / h;
            if !w.is_finite()
                || !h.is_finite()
                || w <= 0.0
                || h <= 0.0
                || !(0.05..20.0).contains(&aspect)
            {
                return Err(Error::BadInput("bad aspect".into()));
            }
            let (meta, ops) =
                tools::apply_generated(&app.root, app.jobs.locks(), &id, from, |im| Ops {
                    crop: Some(smart::smart_crop(im, &Ops::default(), aspect)),
                    ..Ops::default()
                })?;
            out.print(
                || format!("{} v{}", id, meta.current),
                || json!({"photo":meta,"crop":ops.to_json()["crop"]}),
            );
        }
    }
    Ok(())
}

pub fn export(app: &App, out: &Out, args: ExportArgs) -> Result<()> {
    use ekphrasis::service::{export_photo, ExportOptions};
    let format = match args.format {
        Format::Jpeg => export::Format::Jpeg,
        Format::Webp => export::Format::Webp,
        Format::Png => export::Format::Png,
    };
    let exported = export_photo(
        app,
        &args.id,
        args.version,
        ExportOptions {
            format,
            quality: args.quality,
            max_side: args.max_side,
            strip_metadata: args.strip_metadata,
        },
    )?;
    // An output path must never clobber a source version or an unrelated file.
    let path = write_new(&args.output, &exported.bytes)?;
    out.print(
        || path.display().to_string(),
        || json!({"path":path,"version":exported.version,"mime":format.mime()}),
    );
    Ok(())
}

pub(super) fn write_new(output: &std::path::Path, bytes: &[u8]) -> Result<std::path::PathBuf> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)?;
    if let Err(e) = file.write_all(bytes).and_then(|_| file.flush()) {
        drop(file);
        let _ = std::fs::remove_file(output);
        return Err(e.into());
    }
    Ok(std::fs::canonicalize(output)?)
}
