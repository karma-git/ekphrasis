//! `doctor`: what works on this machine and what does not.

use serde_json::json;

use super::{exit, Out};
use crate::app::App;
use photo_codex::doctor;

pub fn run(app: &App, out: &Out) -> u8 {
    let checks = doctor::checks(app);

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
    if doctor::all_required_ok(&checks) {
        exit::OK
    } else {
        exit::ERROR
    }
}
