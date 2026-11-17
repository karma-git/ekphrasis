//! `doctor`: what works on this machine and what does not.

use serde_json::json;

use super::{exit, Out};
use crate::app::App;

struct Check {
    name: &'static str,
    ok: bool,
    /// Missing optional parts do not fail the command.
    required: bool,
    detail: String,
}

pub fn run(app: &App, out: &Out) -> u8 {
    let mut checks = Vec::new();

    let codex = which::which("codex");
    checks.push(Check {
        name: "codex",
        ok: codex.is_ok(),
        required: true,
        detail: codex.map_or("codex CLI не найден в PATH".into(), |p| {
            p.display().to_string()
        }),
    });

    let python = pc_codex::python::detect(app.root.base());
    checks.push(Check {
        name: "python",
        ok: python.as_ref().is_some_and(|p| p.has_pillow),
        required: false,
        detail: match &python {
            Some(p) if p.has_pillow => format!("{} (Pillow, numpy)", p.path.display()),
            Some(p) => format!(
                "{}: нет Pillow/numpy — стили только генеративные",
                p.path.display()
            ),
            None => "Python не найден — стили только генеративные".into(),
        },
    });

    for m in pc_masks::models::MODELS {
        let path = app.root.models().join(m.file);
        checks.push(Check {
            name: m.key,
            ok: path.exists(),
            required: false,
            detail: if path.exists() {
                path.display().to_string()
            } else {
                format!("{} скачается при первом использовании", m.file)
            },
        });
    }

    let probe = app.root.data().join(".doctor-probe");
    let writable = std::fs::write(&probe, b"").and_then(|_| std::fs::remove_file(&probe));
    checks.push(Check {
        name: "data",
        ok: writable.is_ok(),
        required: true,
        detail: match writable {
            Ok(()) => app.root.data().display().to_string(),
            Err(e) => format!("{}: {e}", app.root.data().display()),
        },
    });

    out.print(
        || {
            checks
                .iter()
                .map(|c| {
                    let mark = if c.ok { "✓" } else if c.required { "✖" } else { "⚠" };
                    format!("{mark} {:<9} {}", c.name, c.detail)
                })
                .collect::<Vec<_>>()
                .join("\n")
        },
        || {
            checks
                .iter()
                .map(|c| json!({"name": c.name, "ok": c.ok, "required": c.required, "detail": c.detail}))
                .collect()
        },
    );
    if checks.iter().all(|c| c.ok || !c.required) {
        exit::OK
    } else {
        exit::ERROR
    }
}
