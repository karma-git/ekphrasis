//! Ekphrasis for macOS: native iced window over the shared Rust core.

mod app;
mod bootstrap;
mod cache;
mod colors;
mod ctx;
mod env;
mod events;
mod geometry;
mod gestures;
mod i18n;
mod instance;
mod logging;
mod menu;
mod native_preview;
mod screens;
mod settings;
mod shots;
#[cfg(test)]
mod testing;
mod theme;

fn main() -> iced::Result {
    // PATH is process-wide: set it before logging and the instance listener spawn threads.
    env::fix_path();
    i18n::init();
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
        platform_specific: iced::window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        },
        ..Default::default()
    }
}
