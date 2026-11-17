//! Log file `~/Library/Logs/Photo Codex/app.log`, rotated daily (requirement N10).

use std::path::PathBuf;

use tracing_appender::non_blocking::WorkerGuard;

pub fn log_dir() -> PathBuf {
    if let Some(profile) = crate::settings::profile_dir() {
        return profile.join("logs");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Library/Logs/Photo Codex")
}

/// Start logging; keep the guard alive for the whole run so lines are flushed.
pub fn init() -> Option<WorkerGuard> {
    let dir = log_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let appender = tracing_appender::rolling::daily(&dir, "app.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = tracing_subscriber::EnvFilter::try_from_env("PHOTO_CODEX_LOG")
        .unwrap_or_else(|_| "info,wgpu=warn,naga=warn,iced_wgpu=warn".into());
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_ansi(false)
        .try_init()
        .ok()?;
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(
            "panic: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        default_hook(info);
    }));
    Some(guard)
}
