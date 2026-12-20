//! Ekphrasis desktop: native iced window over the shared Rust core.

mod app;
mod bootstrap;
mod cache;
#[cfg(target_os = "macos")]
mod colors;
mod ctx;
#[cfg(target_os = "macos")]
mod env;
mod events;
mod geometry;
#[cfg(target_os = "macos")]
mod gestures;
mod i18n;
mod instance;
mod logging;
mod menu;
#[cfg(target_os = "macos")]
mod native_preview;
#[cfg(target_os = "linux")]
mod native_preview {
    // ImageIO is optional. On Linux the callers use the shared Rust decoder.
    pub fn jpeg(_: &std::path::Path, _: u32) -> Option<image::RgbaImage> {
        None
    }
}
mod presets;
mod screens;
mod settings;
mod shots;
#[cfg(test)]
mod testing;
mod theme;

fn main() -> iced::Result {
    // PATH is process-wide: set it before logging and the instance listener spawn threads.
    #[cfg(target_os = "macos")]
    env::fix_path();
    i18n::init();
    #[cfg(target_os = "macos")]
    settings::migrate_legacy_dirs();
    let _log = logging::init();
    tracing::info!("Ekphrasis {} starting", env!("CARGO_PKG_VERSION"));
    let _instance = match instance::acquire(&settings::support_dir()) {
        Ok(instance::Acquired::AlreadyRunning) => {
            tracing::info!("already running; asked it to come forward");
            return Ok(());
        }
        Ok(instance::Acquired::First(mut inst)) => {
            let (_, empty) = std::sync::mpsc::channel();
            let rx = std::mem::replace(&mut inst.activations, empty);
            let tx = events::external_sender();
            std::thread::spawn(move || {
                while rx.recv().is_ok() {
                    let _ = tx.send(events::External::Activate);
                }
            });
            Some(inst)
        }
        Err(e) => {
            tracing::warn!("single instance check failed: {e}");
            None
        }
    };
    #[cfg(target_os = "macos")]
    let _gestures = gestures::install();
    iced::application(app::State::boot, app::State::update, app::State::view)
        .title("Ekphrasis")
        .theme(app::State::theme)
        .subscription(app::State::subscription)
        .window(window_settings())
        .settings(iced::Settings {
            default_text_size: theme::TEXT.into(),
            ..iced::Settings::default()
        })
        .antialiasing(true)
        .run()
}

fn window_settings() -> iced::window::Settings {
    iced::window::Settings {
        size: iced::Size::new(1280.0, 800.0),
        min_size: Some(iced::Size::new(1000.0, 680.0)),
        exit_on_close_request: false,
        #[cfg(target_os = "macos")]
        platform_specific: iced::window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        },
        #[cfg(target_os = "linux")]
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: "dev.ekphrasis.Ekphrasis".into(),
            ..Default::default()
        },
        ..Default::default()
    }
}
