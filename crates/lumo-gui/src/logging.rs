//! Per-user log, rotated daily.

use std::path::PathBuf;

use tracing_appender::non_blocking::WorkerGuard;

pub fn log_dir() -> PathBuf {
    if let Some(profile) = crate::settings::profile_dir() {
        return profile.join("logs");
    }
    #[cfg(target_os = "macos")]
    {
        crate::settings::home().join("Library/Logs/Lumo")
    }
    #[cfg(target_os = "linux")]
    {
        let dirs = crate::settings::xdg();
        dirs.state_dir()
            .unwrap_or(dirs.data_local_dir())
            .join("logs")
    }
}

/// Start logging; keep the guard alive for the whole run so lines are flushed.
pub fn init() -> Option<WorkerGuard> {
    let dir = log_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let appender = tracing_appender::rolling::daily(&dir, "app.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = lumo::environment::var("LUMO_LOG")
        .ok()
        .and_then(|value| tracing_subscriber::EnvFilter::try_new(value).ok())
        .unwrap_or_else(|| "info,wgpu=warn,naga=warn,iced_wgpu=warn".into());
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
