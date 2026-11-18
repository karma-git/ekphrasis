//! What every screen needs: the shared `App`, caches, server and flags.

use std::sync::Arc;

use photo_codex::app::App;

use crate::cache::Cache;

#[derive(Clone)]
pub struct Ctx {
    pub app: App,
    pub cache: Arc<Cache>,
    /// `codex` found in `PATH` (requirement R3.3).
    pub codex_ok: bool,
}

impl std::fmt::Debug for Ctx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ctx({})", self.app.root.base().display())
    }
}

pub const NO_CODEX: &str = "Codex CLI не найден — см. Настройки → Окружение";

/// Errors travel in messages as text (messages must be `Clone`).
pub type Res<T> = Result<T, String>;

pub fn text(e: pc_core::Error) -> String {
    e.to_string()
}

/// Run blocking work on a worker thread inside the iced tokio runtime (requirement N1).
/// A panic becomes an error message; the window keeps working (requirement N9).
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> pc_core::Result<T> + Send + 'static,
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
