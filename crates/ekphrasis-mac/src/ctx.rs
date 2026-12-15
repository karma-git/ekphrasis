//! What every screen needs: the shared `App`, caches and flags.

use std::sync::Arc;

use ekphrasis::app::App;

use crate::cache::Cache;

#[derive(Clone)]
pub struct Ctx {
    pub app: App,
    pub cache: Arc<Cache>,
    /// `codex` found in `PATH` (requirement R3.3).
    pub codex_ok: bool,
}

impl Ctx {
    pub fn capabilities(&self) -> ekphrasis::providers::Capabilities {
        self.app.providers.capabilities(self.codex_ok)
    }

    pub fn unavailable(&self, role: ek_codex::runner::Role) -> &'static str {
        if self.app.providers.provider(role) == ekphrasis::providers::Provider::Codex {
            crate::i18n::tr(NO_CODEX)
        } else if crate::i18n::language() == crate::i18n::Language::Russian {
            "Провайдер недоступен. Проверьте настройки ИИ."
        } else {
            "Provider unavailable. Check AI settings."
        }
    }
}

impl std::fmt::Debug for Ctx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ctx({})", self.app.root.base().display())
    }
}

pub const NO_CODEX: &str = "Codex CLI не найден — см. Настройки → Окружение";

/// Errors travel in messages as text (messages must be `Clone`).
pub type Res<T> = Result<T, String>;

pub fn text(e: ek_core::Error) -> String {
    e.to_string()
}

/// Run blocking work on a worker thread inside the iced tokio runtime (requirement N1).
/// A panic becomes an error message; the window keeps working (requirement N9).
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> ek_core::Result<T> + Send + 'static,
) -> Res<T> {
    let handle = tokio::runtime::Handle::current();
    match tokio::task::spawn_blocking(move || {
        let _rt = handle.enter();
        f()
    })
    .await
    {
        Ok(r) => r.map_err(text),
        Err(e) => {
            tracing::error!("worker failed: {e}");
            Err(crate::i18n::tr("Внутренняя ошибка, подробности в журнале").into())
        }
    }
}
