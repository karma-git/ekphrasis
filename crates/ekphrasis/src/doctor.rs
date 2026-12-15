//! Environment checks shared by `ekphrasis doctor` and the Mac app (requirements R3.1, R3.2).

use std::path::{Path, PathBuf};

use crate::{app::App, providers::Provider};
use ek_codex::runner::Role;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    /// Missing optional parts do not fail the command.
    pub required: bool,
    pub detail: String,
    /// What to do when the check fails.
    pub hint: String,
}

/// The checks printed by `ekphrasis doctor`, in its order.
pub fn checks(app: &App) -> Vec<Check> {
    let mut checks = Vec::new();

    let codex = which::which("codex");
    let codex_found = codex.is_ok();
    if [app.providers.vision, app.providers.image].contains(&Provider::Codex) {
        checks.push(Check {
            name: "codex",
            ok: codex.is_ok(),
            required: true,
            detail: codex.map_or("codex CLI не найден в PATH".into(), |p| {
                p.display().to_string()
            }),
            hint: "Установите Codex CLI и выполните `codex login` в терминале".into(),
        });
    }

    let renderer = crate::app::renderer();
    checks.push(Check {
        name: "renderer",
        ok: renderer.is_some(),
        required: false,
        detail: renderer.map_or_else(
            || "Рендерер рецептов ekphrasis не найден или не запускается".into(),
            |p| p.display().to_string(),
        ),
        hint: "Переустановите Ekphrasis вместе с CLI и перезапустите приложение".into(),
    });

    for (name, role) in [("vision", Role::Vision), ("images", Role::Image)] {
        let provider = app.providers.provider(role);
        let result = app.providers.validate(role, codex_found);
        let disabled = provider == Provider::Off;
        let detail = match result.as_ref() {
            Err(e) if !disabled => format!("{provider} · {e}"),
            _ => provider.to_string(),
        };
        checks.push(Check {
            name,
            ok: disabled || result.is_ok(),
            required: !disabled,
            detail,
            hint: "Check AI settings, model and provider environment variables".into(),
        });
    }
    let capabilities = app.providers.capabilities(codex_found);
    checks.push(Check {
        name: "capabilities",
        ok: true,
        required: false,
        detail: format!(
            "edits={} ({}) recipes={} images={} QA={} captions={}",
            capabilities.supports_edits,
            app.providers.provider(Role::Edit),
            capabilities.supports_recipes,
            capabilities.supports_image_gen,
            capabilities.supports_qa,
            capabilities.supports_captions
        ),
        hint: "Configuration checks only. No live model call.".into(),
    });
    for m in ek_masks::models::MODELS {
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
            hint: "Скачается при первом использовании вкладки «Стереть и фон»".into(),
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
        hint: "Выберите папку, в которую можно писать".into(),
    });
    checks
}

/// Codex CLI home: `$CODEX_HOME`, else `~/.codex`.
pub fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex")))
}

/// Whether Codex CLI has stored a login (`auth.json` in its home).
/// Shown by the Mac app only; the CLI output stays as it was.
pub fn codex_login(codex_home: &Path) -> Check {
    let auth = codex_home.join("auth.json");
    let ok = auth.is_file();
    Check {
        name: "login",
        ok,
        required: true,
        detail: if ok {
            "вход в Codex выполнен".into()
        } else {
            format!("нет {}", auth.display())
        },
        hint: "Выполните `codex login` в терминале".into(),
    }
}

/// True when every required check passed.
pub fn all_required_ok(checks: &[Check]) -> bool {
    checks.iter().all(|c| c.ok || !c.required)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ek_core::store::Root;

    #[test]
    fn missing_models_fail_with_hint() {
        let t = tempfile::tempdir().unwrap();
        let app = App::new(Root::new(t.path())).unwrap();
        let checks = checks(&app);
        let models: Vec<_> = checks
            .iter()
            .filter(|c| ek_masks::models::MODELS.iter().any(|m| m.key == c.name))
            .collect();
        assert!(!models.is_empty());
        assert!(models.iter().all(|c| !c.ok && !c.hint.is_empty()));
        assert!(checks.iter().all(|c| !c.hint.is_empty()));
        assert!(checks.iter().any(|c| c.name == "data" && c.ok));
    }

    #[test]
    fn codex_login_looks_for_auth_json() {
        let t = tempfile::tempdir().unwrap();
        assert!(!codex_login(t.path()).ok);
        std::fs::write(t.path().join("auth.json"), b"{}").unwrap();
        assert!(codex_login(t.path()).ok);
    }
}
