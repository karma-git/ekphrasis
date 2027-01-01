//! Application state, routing, banners, modals, quit (design §4–§5).

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::keyboard::{self, key, Modifiers};
use iced::widget::{
    button, center, column, container, opaque, row, scrollable, space, stack, text,
};
use iced::{event, window, Alignment, Color, Element, Length, Subscription, Task, Theme};
use lumo::app::App;
use lumo_core::upload::UploadResult;

use crate::bootstrap;
use crate::cache::Cache;
use crate::ctx::{blocking, Ctx, Res};
use crate::events::{self, External, Source, Watch};
use crate::menu::{self, Command};
use crate::screens::batch::{self, BatchScreen};
use crate::screens::gallery::{self, muted, Gallery};
use crate::screens::photo::hud::video;
use crate::screens::photo::{self, export, PhotoScreen, Tab};
use crate::screens::settings::{self as settings_screen, SettingsScreen};
use crate::screens::style::{self, StyleScreen};
use crate::screens::styles::{self, StylesScreen};
use crate::settings::{self, Settings};
use crate::theme::{self, BannerKind, Mode};

/// Banners disappear after this long.
pub const BANNER_TTL: Duration = Duration::from_secs(8);
/// "Cancel and quit" waits this long for jobs to stop.
const CANCEL_WAIT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Gallery,
    Photo(String),
    Styles,
    Style(String),
    Tweak(String, Vec<String>, bool),
    Batch(String),
    Settings,
}

/// A prepared root: the shared `App` and the folder lock.
#[derive(Clone)]
pub struct Booted {
    pub app: App,
    pub lock: Arc<Option<File>>,
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for Booted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Booted({})", self.app.root.base().display())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Wait,
    Cancel,
    Stay,
}

#[derive(Debug, Clone)]
pub enum Message {
    Booted(Res<Booted>),
    PickRoot,
    #[cfg(target_os = "macos")]
    PickColor(String),
    RootChosen(Option<PathBuf>),
    Nav(Route),
    Gallery(gallery::Msg),
    Photo(photo::Msg),
    Video(video::Msg),
    Styles(styles::Msg),
    Style(style::Msg),
    Batch(batch::Msg),
    Settings(settings_screen::Msg),
    Changed(Source),
    External(External),
    Key(keyboard::Key, Modifiers, bool),
    Modifiers(Modifiers),
    Window(window::Event),
    CloseRequested,
    Banner(BannerKind, String),
    Dismiss(u64),
    Tick,
    OpenFiles,
    Import(Vec<PathBuf>),
    Imported(Res<Vec<UploadResult>>),
    FlushDrops,
    CloseModal,
    Quit(Choice),
    RootSwitch(Choice),
    Neighbor(String, i32),
    Exit,
    /// Developer screenshots (`shots.rs`): open screen N, then capture it.
    ShotNext(usize),
    ShotCapture(usize),
    ShotTaken(usize, window::Screenshot),
}

impl Message {
    pub fn error(text: String) -> Self {
        Message::Banner(BannerKind::Error, text)
    }
    pub fn warning(text: &str) -> Self {
        Message::Banner(BannerKind::Warning, text.into())
    }
    pub fn info(text: String) -> Self {
        Message::Banner(BannerKind::Info, text)
    }
}

pub enum Screen {
    Pick,
    Loading,
    Gallery(Gallery),
    Photo(Box<PhotoScreen>),
    Video(Box<video::Video>),
    Styles(StylesScreen),
    Style(Box<StyleScreen>),
    Batch(BatchScreen),
    Settings(SettingsScreen),
}

pub enum Modal {
    Report(Vec<UploadResult>),
    Quit(usize),
    ChangeRoot(PathBuf, usize),
}

struct Banner {
    id: u64,
    kind: BannerKind,
    text: String,
    at: Instant,
}

pub struct State {
    mode: Mode,
    settings: Settings,
    settings_dir: PathBuf,
    ctx: Option<Ctx>,
    _lock: Arc<Option<File>>,
    epoch: u64,
    screen: Screen,
    modal: Option<Modal>,
    banners: Vec<Banner>,
    next_banner: u64,
    modifiers: Modifiers,
    drops: Vec<PathBuf>,
    quit_when_idle: bool,
    pending_root: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    _menu: Option<muda::Menu>,
    #[cfg(target_os = "macos")]
    _color_panel: Option<crate::colors::Panel>,
}

/// Prepare `root` and create the shared `App`.
pub async fn boot_root(root: PathBuf, providers: Option<lumo::providers::Config>) -> Res<Booted> {
    blocking(move || {
        let prepared = bootstrap::prepare(&root)?;
        let warnings = prepared
            .warnings
            .iter()
            .map(|w| match w {
                bootstrap::Warning::OtherWindow => {
                    crate::i18n::tr("На этой папке уже работает другое окно Lumo").to_owned()
                }
            })
            .collect();
        let app = App::with_providers(
            prepared.root,
            providers.unwrap_or_else(lumo::providers::Config::from_env),
        )?;
        Ok(Booted {
            app,
            lock: Arc::new(prepared.lock),
            warnings,
        })
    })
    .await
}

/// Native "open images" dialog; empty when cancelled.
pub async fn pick_images() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    let formats = ["png", "jpg", "jpeg", "webp", "heic", "heif"];
    #[cfg(target_os = "linux")]
    let formats = ["png", "jpg", "jpeg", "webp"];
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::tr("Открыть фото"))
        .add_filter(crate::i18n::tr("Изображения"), &formats)
        .pick_files()
        .await
        .map(|files| files.into_iter().map(|f| f.path().to_path_buf()).collect())
        .unwrap_or_default()
}

async fn pick_folder() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::tr("Выберите папку Lumo"))
        .pick_folder()
        .await
        .map(|f| f.path().to_path_buf())
}

/// Overlay `content` as a centered dialog over `base`.
pub fn modal<'a>(
    base: impl Into<Element<'a, Message>>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    stack![
        base.into(),
        opaque(
            center(container(content).padding(22).style(theme::card)).style(|_t: &Theme| {
                container::Style {
                    background: Some(
                        Color {
                            a: 0.5,
                            ..Color::BLACK
                        }
                        .into(),
                    ),
                    ..Default::default()
                }
            })
        )
    ]
    .into()
}

fn running(ctx: &Ctx) -> usize {
    ctx.app.jobs.running().len() + ctx.app.batches.running().len()
}

fn listen(e: iced::Event, status: event::Status, _w: window::Id) -> Option<Message> {
    match e {
        iced::Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => Some(Message::Modifiers(m)),
        iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
            if status == event::Status::Ignored =>
        {
            Some(Message::Key(key, modifiers, true))
        }
        iced::Event::Keyboard(keyboard::Event::KeyReleased { key, modifiers, .. }) => {
            Some(Message::Key(key, modifiers, false))
        }
        _ => None,
    }
}

impl State {
    pub fn boot() -> (Self, Task<Message>) {
        let settings_dir = settings::support_dir();
        let settings = Settings::load(&settings_dir);
        #[cfg(target_os = "macos")]
        let menu = menu::install();
        #[cfg(target_os = "macos")]
        events::forward_menu_events();
        let mut s = Self {
            mode: Mode::detect(),
            settings,
            settings_dir,
            ctx: None,
            _lock: Arc::new(None),
            epoch: 0,
            screen: Screen::Pick,
            modal: None,
            banners: vec![],
            next_banner: 0,
            modifiers: Modifiers::empty(),
            drops: vec![],
            quit_when_idle: false,
            pending_root: None,
            #[cfg(target_os = "macos")]
            _menu: menu,
            #[cfg(target_os = "macos")]
            _color_panel: None,
        };
        let task = match s.settings.root.clone().filter(|r| r.is_dir()) {
            Some(root) => {
                s.screen = Screen::Loading;
                Task::perform(boot_root(root, s.settings.providers), Message::Booted)
            }
            None => Task::none(),
        };
        (s, task)
    }

    fn banner(&mut self, kind: BannerKind, text: String) {
        if kind == BannerKind::Error {
            tracing::error!("{text}");
        }
        if self.banners.iter().any(|b| b.text == text) {
            return;
        }
        self.next_banner += 1;
        self.banners.push(Banner {
            id: self.next_banner,
            kind,
            text,
            at: Instant::now(),
        });
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.settings_dir) {
            self.banner(
                BannerKind::Error,
                crate::trf!(
                    "Настройки не сохранились: {e}",
                    "Could not save settings: {e}"
                ),
            );
        }
    }

    fn navigate(&mut self, route: Route) -> Task<Message> {
        let Some(ctx) = self.ctx.clone() else {
            return Task::none();
        };
        self.modal = None;
        let (screen, task) = match route {
            Route::Gallery => {
                let (s, t) = Gallery::new(&ctx);
                (Screen::Gallery(s), t)
            }
            Route::Photo(pid) => {
                let (s, t) = PhotoScreen::new(
                    &ctx,
                    pid,
                    self.settings.default_preset,
                    self.settings.photo_tab,
                );
                (Screen::Photo(Box::new(s)), t)
            }
            Route::Styles => {
                let (s, t) = StylesScreen::new(&ctx);
                (Screen::Styles(s), t)
            }
            Route::Style(sid) => {
                let (s, t) = StyleScreen::new(&ctx, sid);
                (Screen::Style(Box::new(s)), t)
            }
            Route::Tweak(sid, ids, from_original) => {
                let (mut s, t) = StyleScreen::new(&ctx, sid);
                s.tweak_batch(ids, from_original);
                (Screen::Style(Box::new(s)), t)
            }
            Route::Batch(bid) => {
                let (s, t) = BatchScreen::new(&ctx, bid);
                (Screen::Batch(s), t)
            }
            Route::Settings => {
                let (s, t) = SettingsScreen::new(&ctx);
                (Screen::Settings(s), t)
            }
        };
        self.screen = screen;
        task
    }

    fn refresh(&mut self, source: Source) -> Task<Message> {
        let Some(ctx) = self.ctx.clone() else {
            return Task::none();
        };
        match &mut self.screen {
            Screen::Gallery(_) => gallery::load(&ctx),
            Screen::Photo(p) => match source {
                Source::Styles => photo::load_styles(&ctx),
                _ => p.refresh(&ctx),
            },
            Screen::Styles(_) => StylesScreen::load(&ctx),
            Screen::Style(s) => s.refresh(&ctx),
            Screen::Batch(b) => b.refresh(&ctx),
            _ => Task::none(),
        }
    }

    fn quit(&mut self) -> Task<Message> {
        match &self.ctx {
            Some(ctx) if running(ctx) > 0 => {
                self.modal = Some(Modal::Quit(running(ctx)));
                Task::none()
            }
            _ => self.exit(),
        }
    }

    fn exit(&self) -> Task<Message> {
        Task::done(Message::Exit)
    }

    fn cancel_all(ctx: &Ctx) {
        for pid in ctx.app.jobs.running() {
            ctx.app.jobs.cancel(&pid);
        }
        for bid in ctx.app.batches.running() {
            ctx.app.batches.cancel(&bid);
        }
    }

    fn wait_stopped(ctx: &Ctx) -> Task<()> {
        let app = ctx.app.clone();
        Task::perform(
            async move {
                let until = Instant::now() + CANCEL_WAIT;
                while Instant::now() < until
                    && app.jobs.running().len() + app.batches.running().len() > 0
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
            |_| (),
        )
    }

    fn switch_root(&mut self, root: PathBuf) -> Task<Message> {
        self.settings.root = Some(root.clone());
        self.save_settings();
        self.screen = Screen::Loading;
        self.modal = None;
        self.ctx = None;
        self._lock = Arc::new(None);
        Task::perform(boot_root(root, self.settings.providers), Message::Booted)
    }

    fn import(&mut self, paths: Vec<PathBuf>) -> Task<Message> {
        let Some(ctx) = &self.ctx else {
            return Task::none();
        };
        let paths: Vec<_> = paths.into_iter().filter(|p| p.is_file()).collect();
        if paths.is_empty() {
            return Task::none();
        }
        let app = ctx.app.clone();
        Task::perform(
            blocking(move || lumo::service::import_paths(&app, &paths)),
            Message::Imported,
        )
    }

    fn export(&self) -> Option<&export::Export> {
        match &self.screen {
            Screen::Photo(p) => p.export.as_ref(),
            _ => None,
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        if self.export().is_some() {
            match message {
                Message::Nav(_)
                | Message::Neighbor(..)
                | Message::OpenFiles
                | Message::Import(_)
                | Message::PickRoot
                | Message::RootChosen(_)
                | Message::Window(window::Event::FileDropped(_))
                | Message::CloseRequested => return Task::none(),
                #[cfg(target_os = "macos")]
                Message::External(External::Pinch { .. } | External::Color(_))
                | Message::PickColor(_) => return Task::none(),
                Message::CloseModal => {
                    return self.update(Message::Photo(photo::Msg::Export(export::Msg::Close)))
                }
                // Defer pending root changes and quit requests until dismissal.
                Message::Changed(source) => return self.refresh(source),
                _ => {}
            }
        }
        match message {
            Message::Booted(Ok(b)) => {
                let codex_ok = which::which("codex").is_ok();
                let needs_codex = [b.app.providers.vision, b.app.providers.image]
                    .contains(&lumo::providers::Provider::Codex);
                let cache_dir = settings::cache_dir();
                self.ctx = Some(Ctx {
                    app: b.app,
                    cache: Arc::new(Cache::new(cache_dir)),
                    codex_ok,
                });
                self._lock = b.lock;
                self.epoch += 1;
                for w in b.warnings {
                    self.banner(BannerKind::Warning, w);
                }
                if needs_codex && !codex_ok {
                    self.banner(
                        BannerKind::Warning,
                        crate::i18n::tr(crate::ctx::NO_CODEX).into(),
                    );
                }
                let nav = self.navigate(Route::Gallery);
                if crate::shots::dir().is_some() {
                    return Task::batch([nav, Task::done(Message::ShotNext(0))]);
                }
                nav
            }
            Message::Booted(Err(e)) => {
                self.screen = Screen::Pick;
                self.banner(
                    BannerKind::Error,
                    crate::trf!("Папка не открылась: {e}", "Could not open folder: {e}"),
                );
                Task::none()
            }
            Message::ShotNext(i) => {
                let Some(ctx) = &self.ctx else {
                    return Task::none();
                };
                let routes = crate::shots::routes(&ctx.app);
                let Some((_, route)) = routes.get(i).cloned() else {
                    return iced::exit();
                };
                let nav = self.navigate(route);
                let wait = Task::perform(tokio::time::sleep(crate::shots::SETTLE), move |_| {
                    Message::ShotCapture(i)
                });
                Task::batch([nav, wait])
            }
            Message::ShotCapture(i) => window::latest()
                .and_then(window::screenshot)
                .map(move |shot| Message::ShotTaken(i, shot)),
            Message::ShotTaken(i, shot) => {
                if let Some(ctx) = &self.ctx {
                    let routes = crate::shots::routes(&ctx.app);
                    if let Some((name, _)) = routes.get(i) {
                        match crate::shots::save(&shot, name, i) {
                            Some(path) => eprintln!("shot: {}", path.display()),
                            None => eprintln!("shot {name}: save failed"),
                        }
                    }
                }
                Task::done(Message::ShotNext(i + 1))
            }
            Message::PickRoot => Task::perform(pick_folder(), Message::RootChosen),
            #[cfg(target_os = "macos")]
            Message::PickColor(initial) => {
                self._color_panel = crate::colors::Panel::open(&initial);
                Task::none()
            }
            Message::RootChosen(None) => Task::none(),
            Message::RootChosen(Some(root)) => match &self.ctx {
                Some(ctx) if running(ctx) > 0 => {
                    self.modal = Some(Modal::ChangeRoot(root, running(ctx)));
                    Task::none()
                }
                _ => self.switch_root(root),
            },
            Message::RootSwitch(choice) => {
                let Some(Modal::ChangeRoot(root, _)) = self.modal.take() else {
                    return Task::none();
                };
                match choice {
                    Choice::Stay => {
                        self.pending_root = None;
                        Task::none()
                    }
                    Choice::Wait => {
                        self.pending_root = Some(root);
                        self.banner(
                            BannerKind::Info,
                            crate::i18n::tr("Папка сменится, когда закончатся задачи").into(),
                        );
                        Task::none()
                    }
                    Choice::Cancel => {
                        let Some(ctx) = self.ctx.clone() else {
                            return self.switch_root(root);
                        };
                        Self::cancel_all(&ctx);
                        self.pending_root = Some(root);
                        Self::wait_stopped(&ctx).map(|_| Message::Changed(Source::Jobs))
                    }
                }
            }
            Message::Nav(route) => self.navigate(route),
            Message::Gallery(m) => {
                let (Some(ctx), Screen::Gallery(g)) = (self.ctx.clone(), &mut self.screen) else {
                    return Task::none();
                };
                g.update(&ctx, m, self.modifiers)
            }
            Message::Video(m) => {
                let Some(ctx) = &self.ctx else {
                    return Task::none();
                };
                video::update(&mut self.screen, ctx, m)
            }
            Message::Photo(photo::Msg::Hud(m)) if matches!(self.screen, Screen::Video(_)) => {
                if let (Some(ctx), Screen::Video(v)) = (&self.ctx, &mut self.screen) {
                    return v.edit(ctx, m);
                }
                Task::none()
            }
            Message::Photo(m) => {
                let (Some(ctx), Screen::Photo(p)) = (self.ctx.clone(), &mut self.screen) else {
                    return Task::none();
                };
                // Only deliberate choices count. Showing job progress or visiting
                // AI setup with no usable provider must not replace the preference.
                let tab = match m {
                    photo::Msg::Tab(tab) if tab.usable(&ctx) => Some(tab),
                    _ => None,
                };
                let task = p.update(&ctx, m);
                if tab.is_some() && self.settings.photo_tab != tab {
                    self.settings.photo_tab = tab;
                    self.save_settings();
                }
                task
            }
            Message::Styles(m) => {
                let (Some(ctx), Screen::Styles(s)) = (self.ctx.clone(), &mut self.screen) else {
                    return Task::none();
                };
                s.update(&ctx, m)
            }
            Message::Style(m) => {
                let (Some(ctx), Screen::Style(s)) = (self.ctx.clone(), &mut self.screen) else {
                    return Task::none();
                };
                s.update(&ctx, m)
            }
            Message::Batch(m) => {
                let (Some(ctx), Screen::Batch(b)) = (self.ctx.clone(), &mut self.screen) else {
                    return Task::none();
                };
                b.update(&ctx, m)
            }
            Message::Settings(m) => self.settings_update(m),
            Message::Changed(source) => {
                if let Some(ctx) = &self.ctx {
                    if running(ctx) == 0 {
                        if self.quit_when_idle {
                            return self.exit();
                        }
                        if let Some(root) = self.pending_root.take() {
                            return self.switch_root(root);
                        }
                    }
                }
                self.refresh(source)
            }
            Message::External(External::Activate) => window::latest().and_then(window::gain_focus),
            #[cfg(target_os = "macos")]
            Message::External(External::Color(hex)) => match (&self.ctx, &mut self.screen) {
                (Some(ctx), Screen::Photo(p)) if p.tab == Tab::Erase => {
                    p.update(ctx, photo::Msg::Erase(photo::erase::Msg::Color(hex)))
                }
                _ => Task::none(),
            },
            #[cfg(target_os = "macos")]
            Message::External(External::Pinch { delta, x, y }) => {
                match (&self.ctx, &mut self.screen) {
                    (Some(ctx), Screen::Photo(p)) => p.pinch(ctx, delta, iced::Point::new(x, y)),
                    _ => Task::none(),
                }
            }
            #[cfg(target_os = "macos")]
            Message::External(External::Menu(id)) => match menu::command(&id) {
                Some(c) => self.command(c),
                None => Task::none(),
            },
            Message::Modifiers(m) => {
                self.modifiers = m;
                Task::none()
            }
            Message::Key(key, modifiers, pressed) => self.key(key, modifiers, pressed),
            Message::Window(window::Event::Opened { .. }) => {
                tracing::info!("main window opened");
                Task::none()
            }
            Message::Window(window::Event::Focused) => {
                self.mode = Mode::detect();
                Task::none()
            }
            Message::Window(window::Event::FileDropped(path)) => {
                let first = self.drops.is_empty();
                self.drops.push(path);
                if first {
                    Task::perform(tokio::time::sleep(Duration::from_millis(150)), |_| {
                        Message::FlushDrops
                    })
                } else {
                    Task::none()
                }
            }
            Message::Window(window::Event::Resized(size)) => match (&self.ctx, &mut self.screen) {
                (Some(ctx), Screen::Photo(p)) => p.resize(ctx, size.width),
                _ => Task::none(),
            },
            Message::Window(_) => Task::none(),
            Message::FlushDrops => {
                let paths = std::mem::take(&mut self.drops);
                self.import(paths)
            }
            Message::CloseRequested => self.quit(),
            Message::Banner(kind, text) => {
                self.banner(kind, text);
                Task::none()
            }
            Message::Dismiss(id) => {
                self.banners.retain(|b| b.id != id);
                Task::none()
            }
            Message::Tick => {
                self.banners.retain(|b| b.at.elapsed() < BANNER_TTL);
                Task::none()
            }
            Message::OpenFiles => Task::perform(pick_images(), Message::Import),
            Message::Import(paths) => self.import(paths),
            Message::Imported(Ok(results)) if results.is_empty() => Task::none(),
            Message::Imported(Ok(results)) => {
                self.modal = Some(Modal::Report(results));
                self.refresh(Source::Disk)
            }
            Message::Imported(Err(e)) => {
                self.banner(BannerKind::Error, e);
                Task::none()
            }
            Message::CloseModal => {
                self.modal = None;
                Task::none()
            }
            Message::Quit(choice) => {
                self.modal = None;
                let Some(ctx) = self.ctx.clone() else {
                    return self.exit();
                };
                match choice {
                    Choice::Stay => {
                        self.quit_when_idle = false;
                        Task::none()
                    }
                    Choice::Wait => {
                        self.quit_when_idle = true;
                        self.banner(
                            BannerKind::Info,
                            crate::i18n::tr("Приложение закроется, когда закончатся задачи").into(),
                        );
                        Task::none()
                    }
                    Choice::Cancel => {
                        Self::cancel_all(&ctx);
                        self.quit_when_idle = true;
                        Self::wait_stopped(&ctx).map(|_| Message::Exit)
                    }
                }
            }
            Message::Neighbor(pid, delta) => {
                let Some(ctx) = &self.ctx else {
                    return Task::none();
                };
                let app = ctx.app.clone();
                Task::perform(
                    blocking(move || {
                        let photos = app.root.list_photos()?;
                        let i = photos.iter().position(|p| p.id == pid);
                        let j = i.and_then(|i| i.checked_add_signed(delta as isize));
                        Ok(j.and_then(|j| photos.get(j)).map(|p| p.id.clone()))
                    }),
                    |r| match r {
                        Ok(Some(pid)) => Message::Nav(Route::Photo(pid)),
                        _ => Message::Tick,
                    },
                )
            }
            Message::Exit => iced::exit(),
        }
    }

    fn settings_update(&mut self, m: settings_screen::Msg) -> Task<Message> {
        use settings_screen::Msg as S;
        let Some(ctx) = self.ctx.clone() else {
            return Task::none();
        };
        let Screen::Settings(s) = &mut self.screen else {
            return Task::none();
        };
        match m {
            S::Checks(Ok(c)) => {
                s.checks = Some(c);
                Task::none()
            }
            S::Checks(Err(e)) => Task::done(Message::error(e)),
            S::Recheck => {
                s.checks = None;
                if let Some(ctx) = &mut self.ctx {
                    ctx.codex_ok = which::which("codex").is_ok();
                }
                settings_screen::run_checks(&ctx)
            }
            S::DefaultPreset(preset) => {
                self.settings.default_preset = preset;
                self.save_settings();
                Task::none()
            }
            S::Vision(provider) => {
                s.providers.vision = provider;
                Task::none()
            }
            S::Image(provider) => {
                s.providers.image = provider;
                Task::none()
            }
            S::ImageEdits(enabled) => {
                s.providers.image_edits = enabled;
                Task::none()
            }
            S::SaveProviders => {
                if running(&ctx) > 0 {
                    return Task::done(Message::error(crate::trf!(
                        "Дождитесь завершения задач",
                        "Wait for running jobs to finish"
                    )));
                }
                let mut next = self.settings.clone();
                next.providers = Some(s.providers);
                if let Err(e) = next.save(&self.settings_dir) {
                    return Task::done(Message::error(e.to_string()));
                }
                self.settings = next;
                self.switch_root(ctx.app.root.base().to_owned())
            }
            S::ChangeRoot => Task::perform(pick_folder(), Message::RootChosen),
        }
    }

    fn command(&mut self, c: Command) -> Task<Message> {
        if self.export().is_some() || (c == Command::Export && self.modal.is_some()) {
            return Task::none();
        }
        match c {
            Command::Settings => self.navigate(Route::Settings),
            Command::Quit => self.quit(),
            Command::Open => Task::done(Message::OpenFiles),
            Command::Export => self.update(Message::Photo(photo::Msg::Export(export::Msg::Open))),
            Command::Undo => match &self.screen {
                Screen::Photo(p) if p.tab == Tab::Erase => {
                    Task::done(Message::Photo(photo::Msg::Erase(photo::erase::Msg::Undo)))
                }
                _ => Task::none(),
            },
            Command::Gallery => self.navigate(Route::Gallery),
            Command::Styles => self.navigate(Route::Styles),
        }
    }

    fn key(&mut self, key: keyboard::Key, modifiers: Modifiers, pressed: bool) -> Task<Message> {
        if self.export().is_some() {
            return match key.as_ref() {
                keyboard::Key::Named(key::Named::Escape) if pressed => {
                    self.update(Message::CloseModal)
                }
                keyboard::Key::Named(key::Named::Tab) if pressed => {
                    export::focus::cycle(modifiers.shift())
                }
                _ => Task::none(),
            };
        }
        if pressed
            && matches!(key.as_ref(), keyboard::Key::Named(key::Named::Escape))
            && self.modal.is_some()
        {
            return Task::done(Message::CloseModal);
        }
        let Some(ctx) = self.ctx.clone() else {
            return Task::none();
        };
        #[cfg(target_os = "linux")]
        if pressed && self.modal.is_none() {
            if let Some(command) = menu::shortcut(&key, modifiers) {
                return self.command(command);
            }
        }
        match &mut self.screen {
            Screen::Gallery(g)
                if pressed
                    && modifiers.command()
                    && key.as_ref() == keyboard::Key::Character("a") =>
            {
                g.select_all(true);
                Task::none()
            }
            Screen::Photo(p) => {
                if let Some(t) = p.key(&ctx, &key, modifiers, pressed) {
                    return t;
                }
                if pressed && !modifiers.command() && p.tab == Tab::Codex {
                    match key.as_ref() {
                        keyboard::Key::Named(key::Named::ArrowLeft) => {
                            return Task::done(Message::Neighbor(p.pid.clone(), -1))
                        }
                        keyboard::Key::Named(key::Named::ArrowRight) => {
                            return Task::done(Message::Neighbor(p.pid.clone(), 1))
                        }
                        _ => {}
                    }
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let body: Element<'_, Message> = match (&self.screen, &self.ctx) {
            (Screen::Pick, _) => self.pick_view(),
            (Screen::Loading, _) | (_, None) => {
                center(text(crate::i18n::tr("Открываю папку…")).style(muted)).into()
            }
            (Screen::Gallery(g), Some(ctx)) => g.view(ctx),
            (Screen::Photo(p), Some(ctx)) => p.view(ctx),
            (Screen::Video(v), Some(_)) => v.view(),
            (Screen::Styles(s), Some(ctx)) => s.view(ctx),
            (Screen::Style(s), Some(ctx)) => s.view(ctx),
            (Screen::Batch(b), Some(ctx)) => b.view(ctx),
            (Screen::Settings(s), Some(ctx)) => s.view(ctx, self.settings.default_preset),
        };
        let mut page = column![self.top_bar()];
        for b in &self.banners {
            page = page.push(
                container(
                    row![
                        text(b.text.as_str()).width(Length::Fill),
                        button(text("✕"))
                            .style(theme::flat)
                            .on_press(Message::Dismiss(b.id))
                    ]
                    .align_y(Alignment::Center),
                )
                .padding([6, 14])
                .style(theme::banner(b.kind)),
            );
        }
        let page = page
            .push(container(body).height(Length::Fill))
            .push(self.status_bar());
        if matches!(self.screen, Screen::Photo(_))
            && (self.modal.is_none() || self.export().is_some())
        {
            return export::focus::page(page.into(), self.export());
        }
        match &self.modal {
            None => page.into(),
            Some(m) => modal(page, self.modal_view(m)),
        }
    }

    fn top_bar(&self) -> Element<'_, Message> {
        let active = match &self.screen {
            Screen::Gallery(_) | Screen::Photo(_) | Screen::Video(_) => 0,
            Screen::Styles(_) | Screen::Style(_) | Screen::Batch(_) => 1,
            Screen::Settings(_) => 2,
            _ => 9,
        };
        let nav = |label: &'static str, i: u8, route: Route| {
            button(text(label).size(crate::theme::TEXT))
                .style(theme::tab(active == i))
                .on_press_maybe(self.ctx.is_some().then_some(Message::Nav(route)))
        };
        container(
            row![
                text("Lumo")
                    .size(crate::theme::TEXT)
                    .font(crate::theme::STRONG),
                space().width(20),
                nav(crate::i18n::tr("Галерея"), 0, Route::Gallery),
                nav(crate::i18n::tr("Стили"), 1, Route::Styles),
                nav(crate::i18n::tr("Настройки"), 2, Route::Settings),
                space::horizontal(),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        )
        // Room for the traffic lights under the transparent title bar.
        .padding(iced::Padding {
            top: 6.0,
            right: 16.0,
            bottom: 6.0,
            left: 84.0,
        })
        .height(44)
        .width(Length::Fill)
        .style(theme::panel)
        .into()
    }

    fn status_bar(&self) -> Element<'_, Message> {
        let mut bar = row![].spacing(12).align_y(Alignment::Center);
        if let Some(ctx) = &self.ctx {
            // The folder name is enough here; the full path lives in Settings.
            let base = ctx.app.root.base();
            let folder = base.file_name().map_or_else(
                || base.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            bar = bar
                .push(text(folder).size(crate::theme::SMALL).style(muted))
                .push(space::horizontal());
            let jobs = running(ctx);
            if jobs > 0 {
                bar = bar.push(
                    text(crate::trf!("Идут задачи: {jobs}", "Running jobs: {jobs}"))
                        .size(crate::theme::SMALL)
                        .style(muted),
                );
            }
        }
        container(bar)
            .padding([6, 14])
            .width(Length::Fill)
            .style(theme::panel)
            .into()
    }

    fn pick_view(&self) -> Element<'_, Message> {
        center(
            column![
                text("Lumo").size(28.0).font(crate::theme::STRONG),
                text(crate::i18n::tr("Выберите папку Lumo: в ней лежат data/, styles/ и models/. Новая папка тоже подойдёт."))
                    .style(muted),
                button(text(crate::i18n::tr("Выбрать папку…")).size(crate::theme::HEADING).font(crate::theme::STRONG)).style(theme::primary).padding([10, 20]).on_press(Message::PickRoot),
            ]
            .spacing(16)
            .align_x(Alignment::Center)
            .max_width(520),
        )
        .into()
    }

    fn modal_view<'a>(&'a self, m: &'a Modal) -> Element<'a, Message> {
        match m {
            Modal::Report(results) => {
                let mut list = column![].spacing(6);
                for r in results {
                    let mut line = row![
                        text(r.name.as_str()).width(Length::Fill),
                        text(r.status.as_str()).style(muted)
                    ]
                    .spacing(10);
                    if let Some(pid) = &r.photo_id {
                        line = line.push(
                            button(text(crate::i18n::tr("Открыть")).size(12.0))
                                .style(theme::secondary)
                                .on_press(Message::Nav(Route::Photo(pid.clone()))),
                        );
                    }
                    list = list.push(line);
                }
                column![
                    text(crate::i18n::tr("Загрузка"))
                        .size(crate::theme::HEADING)
                        .font(crate::theme::STRONG),
                    scrollable(list).height(Length::Shrink),
                    row![
                        space::horizontal(),
                        button(text(crate::i18n::tr("В галерею")))
                            .style(theme::secondary)
                            .on_press(Message::Nav(Route::Gallery)),
                        button(text(crate::i18n::tr("Закрыть")))
                            .style(theme::primary)
                            .on_press(Message::CloseModal)
                    ]
                    .spacing(10)
                ]
                .spacing(14)
                .width(520)
                .into()
            }
            Modal::Quit(n) => choice_dialog(
                crate::trf!(
                    "Идут задачи: {n}. Выйти сейчас?",
                    "Running jobs: {n}. Quit now?"
                ),
                Message::Quit(Choice::Wait),
                Message::Quit(Choice::Cancel),
                Message::Quit(Choice::Stay),
                crate::i18n::tr("Отменить и выйти"),
                crate::i18n::tr("Не выходить"),
            ),
            Modal::ChangeRoot(root, n) => choice_dialog(
                crate::trf!(
                    "Идут задачи: {n}. Сменить папку на {}?",
                    "Running jobs: {n}. Switch folder to {}?",
                    root.display()
                ),
                Message::RootSwitch(Choice::Wait),
                Message::RootSwitch(Choice::Cancel),
                Message::RootSwitch(Choice::Stay),
                crate::i18n::tr("Отменить и сменить"),
                crate::i18n::tr("Не менять"),
            ),
        }
    }

    pub fn theme(&self) -> Theme {
        theme::theme(self.mode)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            window::close_requests().map(|_| Message::CloseRequested),
            window::events().map(|(_, e)| Message::Window(e)),
            event::listen_with(listen),
            events::external().map(Message::External),
        ];
        if let Some(ctx) = &self.ctx {
            subs.push(
                events::changes(Watch {
                    epoch: self.epoch,
                    app: ctx.app.clone(),
                })
                .map(Message::Changed),
            );
        }
        let photo_running = matches!(&self.screen, Screen::Photo(p) if photo::ticking(p));
        if !self.banners.is_empty() || photo_running {
            subs.push(iced::time::every(photo::TICK).map(|_| Message::Tick));
        }
        Subscription::batch(subs)
    }
}

fn choice_dialog<'a>(
    question: String,
    wait: Message,
    cancel: Message,
    stay: Message,
    cancel_label: &'a str,
    stay_label: &'a str,
) -> Element<'a, Message> {
    column![
        text(question)
            .size(crate::theme::HEADING)
            .font(crate::theme::STRONG),
        row![
            button(text(crate::i18n::tr("Дождаться")))
                .style(theme::primary)
                .on_press(wait),
            button(text(cancel_label))
                .style(theme::danger)
                .on_press(cancel),
            button(text(stay_label))
                .style(theme::secondary)
                .on_press(stay),
        ]
        .spacing(10)
    ]
    .spacing(18)
    .max_width(520)
    .into()
}

#[cfg(test)]
mod tests {
    mod export_dialog;

    use super::*;
    use crate::presets::Preset;
    use crate::testing::{fake_ctx_with_codex, PID};

    fn state_with(ctx: Ctx) -> State {
        State {
            mode: Mode::Dark,
            settings: Settings::default(),
            settings_dir: ctx.app.root.base().join("gui-settings"),
            ctx: Some(ctx),
            _lock: Arc::new(None),
            epoch: 1,
            screen: Screen::Loading,
            modal: None,
            banners: vec![],
            next_banner: 0,
            modifiers: Modifiers::empty(),
            drops: vec![],
            quit_when_idle: false,
            pending_root: None,
            #[cfg(target_os = "macos")]
            _menu: None,
            #[cfg(target_os = "macos")]
            _color_panel: None,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn quit_with_and_without_jobs() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = Duration::from_secs(5);
        let mut s = state_with(ctx.clone());
        let _ = s.update(Message::CloseRequested);
        assert!(s.modal.is_none(), "no jobs: quit at once");

        let job = ctx.app.start_edit(PID, "долго", None).unwrap();
        let _ = s.update(Message::CloseRequested);
        assert!(matches!(s.modal, Some(Modal::Quit(1))));
        let _ = s.update(Message::Quit(Choice::Stay));
        assert!(s.modal.is_none() && !s.quit_when_idle);

        let _ = s.update(Message::CloseRequested);
        let _ = s.update(Message::Quit(Choice::Wait));
        assert!(s.quit_when_idle);

        let _ = s.update(Message::CloseRequested);
        let _ = s.update(Message::Quit(Choice::Cancel));
        let done = lumo_core::jobs::wait(&job, Duration::from_secs(5));
        assert_eq!(done.status, lumo_core::jobs::JobStatus::Error, "cancelled");
        assert!(ctx.app.jobs.running().is_empty());
    }

    async fn outputs(task: Task<Message>) -> Vec<Message> {
        use iced::futures::StreamExt;
        let mut messages = Vec::new();
        if let Some(mut stream) = iced_runtime::task::into_stream(task) {
            while let Some(action) = stream.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    messages.push(message);
                }
            }
        }
        messages
    }

    #[tokio::test]
    async fn photo_entry_opens_local_tools_and_remembers_only_usable_choices() {
        use lumo::providers::Provider;
        use std::sync::atomic::Ordering;

        let (_root, mut ctx, codex) = fake_ctx_with_codex();
        ctx.app.providers.vision = Provider::Off;
        ctx.app.providers.image = Provider::Off;
        let mut state = state_with(ctx.clone());
        let mut pending = vec![state.navigate(Route::Photo(PID.into()))];
        let mut preview = false;
        while let Some(task) = pending.pop() {
            for message in outputs(task).await {
                assert!(!matches!(message, Message::Banner(..)), "{message:?}");
                if let Message::Photo(photo::Msg::Tools(photo::tools::Msg::Rendered(
                    (ref pid, 3),
                    _,
                    Ok(_),
                ))) = message
                {
                    assert_eq!(pid, PID);
                    preview = true;
                }
                pending.push(state.update(message));
            }
        }
        assert!(
            preview,
            "the current version should render without a tab click"
        );
        let tab = |state: &State| match &state.screen {
            Screen::Photo(p) => p.tab,
            _ => panic!("expected photo"),
        };
        assert_eq!(tab(&state), Tab::Tools);
        for choice in [Tab::Erase, Tab::Hud, Tab::Tools] {
            let _ = state.update(Message::Photo(photo::Msg::Tab(choice)));
            let _ = state.update(Message::Photo(photo::Msg::Tab(Tab::Codex)));
            assert_eq!(tab(&state), Tab::Codex, "AI setup remains reachable");
            let _ = state.navigate(Route::Photo(crate::testing::OTHER.into()));
            assert_eq!(tab(&state), choice);
            state = state_with(ctx.clone());
            state.settings = Settings::load(&state.settings_dir);
            let _ = state.navigate(Route::Photo(PID.into()));
            assert_eq!(tab(&state), choice);
        }
        ctx.app.providers.image = Provider::Codex;
        state.ctx = Some(ctx.clone());
        let _ = state.update(Message::Photo(photo::Msg::Tab(Tab::Codex)));
        for available in [true, false] {
            ctx.codex_ok = available;
            state = state_with(ctx.clone());
            state.settings = Settings::load(&state.settings_dir);
            assert_eq!(state.settings.photo_tab, Some(Tab::Codex));
            let _ = state.navigate(Route::Photo(PID.into()));
            assert_eq!(tab(&state), if available { Tab::Codex } else { Tab::Tools });
        }
        assert_eq!(codex.runs.load(Ordering::SeqCst), 0);
    }

    // Drain both the initial picture load and any coalesced overlay updates.
    async fn finish_hud(photo: &mut PhotoScreen, ctx: &Ctx, task: Task<Message>) {
        let mut pending = vec![task];
        while let Some(task) = pending.pop() {
            for message in outputs(task).await {
                if let Message::Photo(m @ photo::Msg::Hud(_)) = message {
                    pending.push(photo.update(ctx, m));
                } else {
                    assert!(!matches!(message, Message::Banner(..)), "{message:?}");
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn local_pack_layers_survive_source_removal_and_reopening() {
        use lumo_imaging::hud::{pack, Hud, Layer, Layout};
        use photo::hud::Msg as H;
        let (temp, ctx, codex) = fake_ctx_with_codex();
        let path = temp.path().join("test.lumopack");
        std::fs::write(&path, crate::testing::test_pack()).unwrap();
        let root = &ctx.app.root;
        pack::import(root, &path).unwrap();
        std::fs::remove_file(path).unwrap();
        let (mut photo, _) = PhotoScreen::new(&ctx, PID.into(), Preset::default(), None);
        let before = root.load_meta(PID).unwrap();
        let base = before.current;
        let _ = photo.update(&ctx, photo::Msg::Loaded(Ok(before)));
        let open = photo.update(&ctx, photo::Msg::Tab(Tab::Hud));
        finish_hud(&mut photo, &ctx, open).await;
        for edit in [
            H::Place(false),
            H::Move([0., 0.]),
            H::PickAsset(1),
            H::Place(true),
            H::Place(false),
            H::Move([1., 1.]),
            H::Opacity(65),
            H::Focus(Layer::Menu),
            H::Hide(Layer::Menu),
            H::Apply,
        ] {
            let task = photo.update(&ctx, photo::Msg::Hud(edit));
            finish_hud(&mut photo, &ctx, task).await;
        }
        let saved = root.load_meta(PID).unwrap();
        let frame = saved.versions.last().unwrap();
        let spec: Hud = serde_json::from_value(frame.extra["ps5_overlay"].clone()).unwrap();
        assert_eq!(frame.parent, Some(base));
        assert_eq!(spec.layout, Layout::Stickers);
        assert_eq!(spec.stickers.len(), 2);
        assert_eq!(spec.stickers[0].asset.name, "Star");
        assert_eq!(spec.stickers[0].position, [0., 0.]);
        assert_eq!(spec.stickers[1].opacity, 65);
        let (mut reopened, _) = PhotoScreen::new(&ctx, PID.into(), Preset::default(), None);
        let _ = reopened.update(&ctx, photo::Msg::Loaded(Ok(saved)));
        let open = reopened.update(&ctx, photo::Msg::Tab(Tab::Hud));
        finish_hud(&mut reopened, &ctx, open).await;
        let remove = reopened.update(&ctx, photo::Msg::Hud(H::Hide(Layer::Sticker(0))));
        finish_hud(&mut reopened, &ctx, remove).await;
        let save = reopened.update(&ctx, photo::Msg::Hud(H::Apply));
        finish_hud(&mut reopened, &ctx, save).await;
        let last = root.load_meta(PID).unwrap().versions.pop().unwrap();
        assert_eq!(last.parent, Some(base));
        assert_eq!(
            last.extra["ps5_overlay"]["stickers"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(codex.runs.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hud_is_offline_and_reopens_from_the_clean_parent() {
        use lumo::providers::Provider;
        use lumo_imaging::hud::{Button, Hud};
        use photo::hud::Msg as H;
        let (_root, mut ctx, codex) = fake_ctx_with_codex();
        ctx.app.providers.vision = Provider::Off;
        ctx.app.providers.image = Provider::Off;
        let (mut photo, _) = PhotoScreen::new(&ctx, PID.into(), Preset::default(), None);
        let before = ctx.app.root.load_meta(PID).unwrap();
        let _ = photo.update(&ctx, photo::Msg::Loaded(Ok(before.clone())));
        let _ = photo.update(&ctx, photo::Msg::Show(2));
        let open = photo.update(&ctx, photo::Msg::Tab(Tab::Hud));
        finish_hud(&mut photo, &ctx, open).await;
        let redraw = photo.update(&ctx, photo::Msg::Hud(H::Label(0, "Открыть".into())));
        for edit in [
            H::Add,
            H::Up(3),
            H::Remove(2),
            H::Select(0),
            H::Choose(Button::R2),
            H::Scale(145),
            H::Opacity(80),
            H::Move([0.25, 0.75]),
        ] {
            let _ = photo.update(&ctx, photo::Msg::Hud(edit));
        }
        finish_hud(&mut photo, &ctx, redraw).await;
        assert_eq!(ctx.app.root.load_meta(PID).unwrap(), before);
        let save = photo.update(&ctx, photo::Msg::Hud(H::Apply));
        assert!(photo.busy(&ctx));
        let duplicate = photo.update(&ctx, photo::Msg::Hud(H::Apply));
        assert!(outputs(duplicate).await.is_empty());
        finish_hud(&mut photo, &ctx, save).await;
        assert_eq!(photo.shown, 4);
        let saved = ctx.app.root.load_meta(PID).unwrap();
        assert_eq!(&saved.versions[..4], before.versions.as_slice());
        let v = &saved.versions[4];
        assert_eq!(v.parent, Some(2));
        let spec: Hud = serde_json::from_value(v.extra["ps5_overlay"].clone()).unwrap();
        assert_eq!(spec.position, [0.25, 0.75]);
        assert_eq!(spec.rows.len(), 3);
        assert_eq!(spec.rows[0].label, "Открыть");
        assert_eq!(spec.rows[0].button, Button::R2);

        let (mut next, _) = PhotoScreen::new(&ctx, PID.into(), Preset::default(), None);
        let _ = next.update(&ctx, photo::Msg::Loaded(Ok(saved)));
        let open = next.update(&ctx, photo::Msg::Tab(Tab::Hud));
        finish_hud(&mut next, &ctx, open).await;
        let _ = next.update(&ctx, photo::Msg::Hud(H::Move([0., 0.])));
        let apply = next.update(&ctx, photo::Msg::Hud(H::Apply));
        finish_hud(&mut next, &ctx, apply).await;
        let latest = ctx.app.root.load_meta(PID).unwrap();
        let v = &latest.versions[5];
        assert_eq!(v.parent, Some(2));
        let mut expected = spec;
        expected.position = [0., 0.];
        let clean = ctx
            .app
            .root
            .version_image(PID, &latest.versions[2].file)
            .unwrap();
        let result = ctx.app.root.version_image(PID, &v.file).unwrap();
        assert_eq!(result, expected.apply(clean).unwrap());
        assert_eq!(codex.runs.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hud_keeps_car_and_switch_separate_when_saving_and_reopening() {
        use lumo_imaging::hud::{Character, Hud, Layer, Layout};
        use photo::hud::Msg as H;
        let (_root, ctx, codex) = fake_ctx_with_codex();
        let (mut photo, _) = PhotoScreen::new(&ctx, PID.into(), Preset::default(), None);
        let original = ctx.app.root.load_meta(PID).unwrap();
        let base = original.current;
        let _ = photo.update(&ctx, photo::Msg::Loaded(Ok(original)));
        let open = photo.update(&ctx, photo::Msg::Tab(Tab::Hud));
        finish_hud(&mut photo, &ctx, open).await;
        let first = photo.update(&ctx, photo::Msg::Hud(H::CarMenu { russian: false }));
        for edit in [
            H::Alarm(0),
            H::Alarm(0),
            H::Move([0.3, 0.6]),
            H::Scale(85),
            H::Focus(Layer::Switch),
            H::Character(Character::Lucia),
            H::Move([0.92, 0.93]),
            H::Scale(110),
            H::Opacity(90),
        ] {
            let _ = photo.update(&ctx, photo::Msg::Hud(edit));
        }
        finish_hud(&mut photo, &ctx, first).await;
        let save = photo.update(&ctx, photo::Msg::Hud(H::Apply));
        finish_hud(&mut photo, &ctx, save).await;
        let meta = ctx.app.root.load_meta(PID).unwrap();
        let saved = meta.versions.last().unwrap();
        let mut spec: Hud = serde_json::from_value(saved.extra["ps5_overlay"].clone()).unwrap();
        assert_eq!(spec.layout, Layout::Both);
        assert!(spec.buttons_left && !spec.rows[0].alarm && spec.rows[1].alarm);
        assert_eq!(spec.rows[0].label, "Slim Jim");
        assert_eq!(
            (spec.position, spec.scale, spec.opacity),
            ([0.3, 0.6], 85, 100)
        );
        assert_eq!(spec.switcher.active, Character::Lucia);
        assert_eq!(spec.switcher.position, [0.92, 0.93]);
        assert_eq!((spec.switcher.scale, spec.switcher.opacity), (110, 90));

        let (mut next, _) = PhotoScreen::new(&ctx, PID.into(), Preset::default(), None);
        let _ = next.update(&ctx, photo::Msg::Loaded(Ok(meta)));
        let open = next.update(&ctx, photo::Msg::Tab(Tab::Hud));
        finish_hud(&mut next, &ctx, open).await;
        for edit in [
            H::Hide(Layer::Menu),
            H::Character(Character::Jason),
            H::Apply,
        ] {
            let task = next.update(&ctx, photo::Msg::Hud(edit));
            finish_hud(&mut next, &ctx, task).await;
        }
        let latest = ctx.app.root.load_meta(PID).unwrap();
        let last = latest.versions.last().unwrap();
        spec.layout = Layout::Switch;
        spec.switcher.active = Character::Jason;
        assert_eq!(last.parent, Some(base));
        assert_eq!(
            last.extra["ps5_overlay"],
            serde_json::to_value(&spec).unwrap()
        );
        assert!(!last.prompt.as_deref().unwrap().contains("Slim Jim"));
        let clean = ctx
            .app
            .root
            .version_image(PID, &latest.versions[base as usize].file)
            .unwrap();
        let result = ctx.app.root.version_image(PID, &last.file).unwrap();
        assert!(result == spec.apply(clean).unwrap());
        assert_eq!(codex.runs.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_illustration_waits_for_confirmation_and_uses_the_shown_version() {
        for (preset, marker) in [
            (Preset::GtaVi, "GTA VI"),
            (Preset::Ghibli, "Studio Ghibli"),
            (Preset::Shibuya, "SPECIALZ"),
        ] {
            check_illustration(preset, marker).await;
        }
    }

    async fn check_illustration(preset: Preset, marker: &str) {
        use lumo::providers::Provider;
        use lumo_codex::runner::Task as AiTask;
        use std::sync::atomic::Ordering;

        let (_root, mut ctx, codex) = fake_ctx_with_codex();
        ctx.app.providers.vision = Provider::Off;
        assert!(!ctx.capabilities().supports_edits);
        let (mut photo, open) = PhotoScreen::new(&ctx, PID.into(), Preset::default(), None);
        for message in outputs(open).await {
            if let Message::Photo(m) = message {
                let _ = photo.update(&ctx, m);
            }
        }
        assert_eq!(photo.shown, 3);
        let _ = photo.update(&ctx, photo::Msg::Show(2));
        assert!(photo.prompt.text().contains("GTA VI"));
        if preset != Preset::GtaVi {
            let switch = photo.update(&ctx, photo::Msg::Preset(preset));
            assert!(outputs(switch).await.is_empty());
            assert!(!photo.prompt.text().contains("GTA VI"));
        }
        let draft = photo.prompt.text();
        assert!(draft.contains(marker));
        assert!(ctx.app.jobs.get(PID).is_none());
        assert_eq!(codex.runs.load(Ordering::SeqCst), 0);

        let send = photo.update(&ctx, photo::Msg::Send);
        assert!(outputs(photo.update(&ctx, photo::Msg::Send))
            .await
            .is_empty());
        let [Message::Photo(photo::Msg::Started(pid, Ok(job)))] = &outputs(send).await[..] else {
            panic!("expected exactly one started job");
        };
        assert_eq!(pid, PID);
        // Make the job finish before the UI receives Started.
        let result = lumo_core::jobs::wait(job, Duration::from_secs(5));
        assert_eq!(result.status, lumo_core::jobs::JobStatus::Done);
        let _ = photo.update(&ctx, photo::Msg::Started(pid.clone(), Ok(job.clone())));
        assert_eq!(photo.shown, 4);
        assert!(photo.prompt.is_empty());
        assert!(!photo.busy(&ctx));
        assert_eq!(codex.runs.load(Ordering::SeqCst), 1);
        let req = codex.last_request.lock().unwrap().take().unwrap();
        assert!(
            matches!(req.task, Some(AiTask::Generate { instruction, .. }) if instruction == draft)
        );
        assert!(req.prompt.contains("built-in image generation"));
        assert!(!req.prompt.contains("style-render"));
        assert!(req.prompt.contains("убери людей"));
        assert!(!req.prompt.contains("добавь зерно"));
        let meta = ctx.app.root.load_meta(PID).unwrap();
        assert_eq!(meta.versions[4].parent, Some(2));
        assert_eq!(meta.versions[4].prompt.as_deref(), Some(draft.as_str()));
    }

    #[tokio::test]
    async fn disabled_image_provider_never_routes_illustrations_to_vision() {
        let (_root, mut ctx, _) = fake_ctx_with_codex();
        ctx.app.providers.image = lumo::providers::Provider::Off;
        assert!(ctx.capabilities().supports_edits);
        for preset in Preset::ART {
            let (mut photo, _) = PhotoScreen::new(&ctx, PID.into(), preset, None);
            let draft = photo.prompt.text();
            let messages = outputs(photo.update(&ctx, photo::Msg::Send)).await;
            assert!(matches!(messages.as_slice(), [Message::Banner(..)]));
            assert_eq!(photo.prompt.text(), draft);
            assert!(ctx.app.jobs.get(PID).is_none());
        }
    }

    #[test]
    fn saving_the_default_preset_controls_the_next_photo_including_blank() {
        let (_root, ctx, _) = fake_ctx_with_codex();
        let prompts = crate::presets::Presets::load(&ctx.app.root);
        let mut state = state_with(ctx);
        for preset in Preset::OPTIONS {
            let _ = state.navigate(Route::Settings);
            let _ = state.update(Message::Settings(settings_screen::Msg::DefaultPreset(
                preset,
            )));
            assert_eq!(Settings::load(&state.settings_dir).default_preset, preset);
            let _ = state.navigate(Route::Photo(PID.into()));
            let Screen::Photo(photo) = &state.screen else {
                panic!("expected photo")
            };
            assert_eq!(photo.prompt.text(), prompts.prompt(preset));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_codex_disables_actions() {
        const CHILD: &str = "LUMO_TEST_NO_CODEX";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "app::tests::missing_codex_disables_actions"])
                .env(CHILD, "1")
                .env("PATH", "")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let (_root, mut ctx, _) = fake_ctx_with_codex();
        ctx.codex_ok = which::which("codex").is_ok();
        assert!(!ctx.codex_ok);
        let (mut photo, _) = PhotoScreen::new(&ctx, PID.into(), Preset::Custom, None);
        photo.prompt = iced::widget::text_editor::Content::with_text("сделай светлее");
        let (mut styles, _) = StylesScreen::new(&ctx);
        let (mut style, _) = StyleScreen::new(&ctx, crate::testing::SID.into());
        for task in [
            photo.update(&ctx, photo::Msg::Send),
            styles.update(&ctx, styles::Msg::Create),
            style.update(&ctx, style::Msg::Recompile),
        ] {
            let messages = outputs(task).await;
            assert!(messages
                .iter()
                .any(|m| matches!(m, Message::Banner(_, text) if text.contains("Codex"))));
        }
        assert!(ctx.app.jobs.running().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn root_change_waits_for_jobs() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = Duration::from_secs(5);
        let mut s = state_with(ctx.clone());
        let job = ctx.app.start_edit(PID, "долго", None).unwrap();
        let other = tempfile::tempdir().unwrap();
        let _ = s.update(Message::RootChosen(Some(other.path().to_path_buf())));
        assert!(matches!(s.modal, Some(Modal::ChangeRoot(_, 1))));
        assert_eq!(
            s.ctx.as_ref().unwrap().app.root.base(),
            ctx.app.root.base(),
            "root unchanged"
        );
        let _ = s.update(Message::RootSwitch(Choice::Stay));
        assert!(s.pending_root.is_none());
        let _ = s.update(Message::RootChosen(Some(other.path().to_path_buf())));
        let _ = s.update(Message::RootSwitch(Choice::Wait));
        assert!(s.pending_root.is_some());
        ctx.app.jobs.cancel(PID);
        lumo_core::jobs::wait(&job, Duration::from_secs(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn staying_revokes_a_pending_quit() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = Duration::from_secs(5);
        let job = ctx.app.start_edit(PID, "долго", None).unwrap();
        let mut state = state_with(ctx.clone());
        let _ = state.update(Message::CloseRequested);
        let _ = state.update(Message::Quit(Choice::Wait));
        assert!(state.quit_when_idle);
        let _ = state.update(Message::CloseRequested);
        let _ = state.update(Message::Quit(Choice::Stay));
        assert!(!state.quit_when_idle);
        ctx.app.jobs.cancel(PID);
        lumo_core::jobs::wait(&job, Duration::from_secs(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mixed_import_shows_both_results_and_one_new_photo() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let inputs = lumo_core::testing::test_root();
        let good = inputs.path().join("good.png");
        image::RgbImage::new(4, 4).save(&good).unwrap();
        let bad = inputs.path().join("bad.png");
        std::fs::write(&bad, b"broken").unwrap();
        let before = ctx.app.root.list_photos().unwrap().len();
        let results = lumo::service::import_paths(&ctx.app, &[good, bad]).unwrap();
        let mut state = state_with(ctx.clone());
        let _ = state.update(Message::Imported(Ok(results)));
        let Some(Modal::Report(results)) = state.modal else {
            panic!("import report")
        };
        assert_eq!(results.len(), 2);
        assert_eq!(ctx.app.root.list_photos().unwrap().len(), before + 1);
    }

    #[test]
    fn banners_expire_and_do_not_repeat() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let mut s = state_with(ctx);
        let _ = s.update(Message::error("одно".into()));
        let _ = s.update(Message::error("одно".into()));
        assert_eq!(s.banners.len(), 1);
        s.banners[0].at = Instant::now() - BANNER_TTL - Duration::from_millis(1);
        let _ = s.update(Message::Tick);
        assert!(s.banners.is_empty());
    }

    #[test]
    fn desktop_commands_switch_screens() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let mut s = state_with(ctx);
        #[cfg(target_os = "macos")]
        let _ = s.update(Message::External(External::Menu("styles".into())));
        #[cfg(target_os = "linux")]
        let _ = s.update(Message::Key(
            keyboard::Key::Character("2".into()),
            Modifiers::CTRL,
            true,
        ));
        assert!(matches!(s.screen, Screen::Styles(_)));
        #[cfg(target_os = "macos")]
        let _ = s.update(Message::External(External::Menu("gallery".into())));
        #[cfg(target_os = "linux")]
        let _ = s.update(Message::Key(
            keyboard::Key::Character("1".into()),
            Modifiers::CTRL,
            true,
        ));
        assert!(matches!(s.screen, Screen::Gallery(_)));
    }
}
