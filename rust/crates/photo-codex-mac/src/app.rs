//! Application state, routing, server control, banners, modals, quit (design §4–§5).

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::keyboard::{self, key, Modifiers};
use iced::widget::{
    button, center, column, container, opaque, row, scrollable, space, stack, text,
};
use iced::{event, window, Alignment, Color, Element, Length, Subscription, Task, Theme};
use pc_core::upload::UploadResult;
use photo_codex::app::App;

use crate::bootstrap;
use crate::cache::Cache;
use crate::ctx::{blocking, Ctx, Res};
use crate::events::{self, External, Source, Watch};
use crate::menu::{self, Command};
use crate::screens::batch::{self, BatchScreen};
use crate::screens::gallery::{self, muted, Gallery};
use crate::screens::photo::{self, PhotoScreen, Tab};
use crate::screens::settings::{self as settings_screen, SettingsScreen};
use crate::screens::style::{self, StyleScreen};
use crate::screens::styles::{self, StylesScreen};
use crate::server::{self, ServerCtl, ServerStatus};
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
    PickColor(String),
    RootChosen(Option<PathBuf>),
    Nav(Route),
    Gallery(gallery::Msg),
    Photo(photo::Msg),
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
    Server(ServerStatus),
    ServerStart,
    ServerStop,
    ServerOpen,
    ServerProbe(u16, bool),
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
    server: ServerCtl,
    modifiers: Modifiers,
    drops: Vec<PathBuf>,
    quit_when_idle: bool,
    pending_root: Option<PathBuf>,
    _menu: Option<muda::Menu>,
    _color_panel: Option<crate::colors::Panel>,
}

/// Prepare `root` and create the shared `App`.
pub async fn boot_root(root: PathBuf) -> Res<Booted> {
    blocking(move || {
        let prepared = bootstrap::prepare(&root)?;
        let warnings = prepared
            .warnings
            .iter()
            .map(|w| match w {
                bootstrap::Warning::OtherWindow => {
                    crate::i18n::tr("На этой папке уже работает другое окно Photo Codex").to_owned()
                }
            })
            .collect();
        let app = App::new(prepared.root)?;
        Ok(Booted {
            app,
            lock: Arc::new(prepared.lock),
            warnings,
        })
    })
    .await
}

/// Finish stopping the old listener before a new root can autostart its server.
async fn stop_then_boot(server: ServerCtl, root: PathBuf) -> Res<Booted> {
    server.stop().await;
    boot_root(root).await
}

/// Native "open images" dialog; empty when cancelled.
pub async fn pick_images() -> Vec<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::tr("Открыть фото"))
        .add_filter(
            crate::i18n::tr("Изображения"),
            &["png", "jpg", "jpeg", "webp", "heic", "heif"],
        )
        .pick_files()
        .await
        .map(|files| files.into_iter().map(|f| f.path().to_path_buf()).collect())
        .unwrap_or_default()
}

async fn pick_folder() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::tr("Выберите папку Photo Codex"))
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
        let menu = menu::install();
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
            server: ServerCtl::default(),
            modifiers: Modifiers::empty(),
            drops: vec![],
            quit_when_idle: false,
            pending_root: None,
            _menu: menu,
            _color_panel: None,
        };
        let task = match s.settings.root.clone().filter(|r| r.is_dir()) {
            Some(root) => {
                s.screen = Screen::Loading;
                Task::perform(boot_root(root), Message::Booted)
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

    fn start_server(&self) -> Task<Message> {
        let Some(ctx) = &self.ctx else {
            return Task::none();
        };
        let (ctl, app, port) = (self.server.clone(), ctx.app.clone(), self.settings.port);
        Task::perform(async move { ctl.start(app, port).await }, Message::Server)
    }

    fn stop_server(&self) -> Task<Message> {
        let ctl = self.server.clone();
        Task::perform(async move { ctl.stop().await }, Message::Server)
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
                let (s, t) = PhotoScreen::new(&ctx, pid);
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
            Route::Batch(bid) => {
                let (s, t) = BatchScreen::new(&ctx, bid);
                (Screen::Batch(s), t)
            }
            Route::Settings => {
                let (s, t) = SettingsScreen::new(&ctx, &self.settings);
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
        let ctl = self.server.clone();
        Task::perform(async move { ctl.stop().await }, |_| Message::Exit)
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
        let server = self.server.clone();
        self.ctx = None;
        self._lock = Arc::new(None);
        Task::perform(stop_then_boot(server, root), Message::Booted)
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
            blocking(move || photo_codex::service::import_paths(&app, &paths)),
            Message::Imported,
        )
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Booted(Ok(b)) => {
                let codex_ok = which::which("codex").is_ok();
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
                if !codex_ok {
                    self.banner(
                        BannerKind::Warning,
                        crate::i18n::tr(crate::ctx::NO_CODEX).into(),
                    );
                }
                let nav = self.navigate(Route::Gallery);
                if crate::shots::dir().is_some() {
                    return Task::batch([nav, Task::done(Message::ShotNext(0))]);
                }
                if self.settings.autostart_server {
                    Task::batch([nav, self.start_server()])
                } else {
                    nav
                }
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
            Message::Photo(m) => {
                let (Some(ctx), Screen::Photo(p)) = (self.ctx.clone(), &mut self.screen) else {
                    return Task::none();
                };
                p.update(&ctx, m)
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
            Message::External(External::Color(hex)) => match (&self.ctx, &mut self.screen) {
                (Some(ctx), Screen::Photo(p)) if p.tab == Tab::Erase => {
                    p.update(ctx, photo::Msg::Erase(photo::erase::Msg::Color(hex)))
                }
                _ => Task::none(),
            },
            Message::External(External::Pinch { delta, x, y }) => {
                match (&self.ctx, &mut self.screen) {
                    (Some(ctx), Screen::Photo(p)) => p.pinch(ctx, delta, iced::Point::new(x, y)),
                    _ => Task::none(),
                }
            }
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
            Message::Server(status) => {
                let probe = match &status {
                    ServerStatus::Failed(_) => {
                        let port = self.settings.port;
                        Task::perform(server::probe_photo_codex(port), move |yes| {
                            Message::ServerProbe(port, yes)
                        })
                    }
                    _ => Task::none(),
                };
                let _ = status;
                probe
            }
            Message::ServerProbe(port, true) => {
                self.banner(
                    BannerKind::Warning,
                    crate::trf!("На порту {port} уже работает сервер Photo Codex. Не запускайте два сервера на одних данных", "Photo Codex is already running on port {port}. Do not run two servers on the same data"),
                );
                Task::none()
            }
            Message::ServerProbe(..) => Task::none(),
            Message::ServerStart => self.start_server(),
            Message::ServerStop => self.stop_server(),
            Message::ServerOpen => {
                if let Some(url) = self.server.status().url() {
                    server::open_in_browser(&url);
                }
                Task::none()
            }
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
                if let Screen::Photo(p) = &mut self.screen {
                    p.export = None;
                }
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
                        let stop = self.server.clone();
                        Self::wait_stopped(&ctx).then(move |_| {
                            let stop = stop.clone();
                            Task::perform(async move { stop.stop().await }, |_| Message::Exit)
                        })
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
            S::Port(p) => {
                s.port = p;
                Task::none()
            }
            S::SavePort => {
                let Some(port) = settings_screen::parse_port(&s.port) else {
                    return Task::done(Message::warning(crate::i18n::tr(
                        "Порт — число от 1024 до 65535",
                    )));
                };
                self.settings.port = port;
                self.save_settings();
                if self.server.status().is_running()
                    || matches!(self.server.status(), ServerStatus::Failed(_))
                {
                    self.start_server()
                } else {
                    Task::none()
                }
            }
            S::Autostart(v) => {
                self.settings.autostart_server = v;
                self.save_settings();
                Task::none()
            }
            S::ChangeRoot => Task::perform(pick_folder(), Message::RootChosen),
        }
    }

    fn command(&mut self, c: Command) -> Task<Message> {
        match c {
            Command::Settings => self.navigate(Route::Settings),
            Command::Quit => self.quit(),
            Command::Open => Task::done(Message::OpenFiles),
            Command::Export => match &self.screen {
                Screen::Photo(_) => {
                    Task::done(Message::Photo(photo::Msg::Export(photo::export::Msg::Open)))
                }
                _ => Task::none(),
            },
            Command::Undo => match &self.screen {
                Screen::Photo(p) if p.tab == Tab::Erase => {
                    Task::done(Message::Photo(photo::Msg::Erase(photo::erase::Msg::Undo)))
                }
                _ => Task::none(),
            },
            Command::Gallery => self.navigate(Route::Gallery),
            Command::Styles => self.navigate(Route::Styles),
            Command::ServerStart => self.start_server(),
            Command::ServerStop => self.stop_server(),
            Command::ServerOpen => Task::done(Message::ServerOpen),
        }
    }

    fn key(&mut self, key: keyboard::Key, modifiers: Modifiers, pressed: bool) -> Task<Message> {
        if pressed
            && matches!(key.as_ref(), keyboard::Key::Named(key::Named::Escape))
            && self.modal.is_some()
        {
            return Task::done(Message::CloseModal);
        }
        let Some(ctx) = self.ctx.clone() else {
            return Task::none();
        };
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
            (Screen::Styles(s), Some(ctx)) => s.view(ctx),
            (Screen::Style(s), Some(ctx)) => s.view(ctx),
            (Screen::Batch(b), Some(ctx)) => b.view(ctx),
            (Screen::Settings(s), Some(ctx)) => s.view(ctx, &self.settings),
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
        match &self.modal {
            None => page.into(),
            Some(m) => modal(page, self.modal_view(m)),
        }
    }

    fn top_bar(&self) -> Element<'_, Message> {
        let active = match &self.screen {
            Screen::Gallery(_) | Screen::Photo(_) => 0,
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
                text("Photo Codex")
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
        let status = self.server.status();
        let color = match &status {
            ServerStatus::Running(_) => theme::palette(self.mode).success,
            ServerStatus::Failed(_) => theme::palette(self.mode).danger,
            _ => theme::palette(self.mode).warning,
        };
        let dot = text("●").size(9).color(color);
        let mut bar = row![
            dot,
            text(status.label()).size(crate::theme::SMALL).style(muted)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        bar = bar.push(space::horizontal());
        if let Some(ctx) = &self.ctx {
            let jobs = running(ctx);
            if jobs > 0 {
                bar = bar.push(
                    text(crate::trf!("Идут задачи: {jobs}", "Running jobs: {jobs}"))
                        .size(12.0)
                        .style(muted),
                );
            }
            // The folder name is enough here; the full path lives in Settings.
            let base = ctx.app.root.base();
            let folder = base.file_name().map_or_else(
                || base.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            bar = bar.push(text(folder).size(crate::theme::SMALL).style(muted));
        }
        let small = |label: &'static str, msg: Message| {
            button(
                text(label)
                    .size(crate::theme::SMALL)
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .padding([3, 10])
            .style(theme::flat)
            .on_press(msg)
        };
        // Only the actions that apply now, instead of a row of disabled buttons.
        if status.is_running() {
            bar = bar
                .push(small(
                    crate::i18n::tr("Открыть в браузере"),
                    Message::ServerOpen,
                ))
                .push(small(
                    crate::i18n::tr("Остановить сервер"),
                    Message::ServerStop,
                ));
        } else if self.ctx.is_some() {
            bar = bar.push(small(
                crate::i18n::tr("Запустить сервер"),
                Message::ServerStart,
            ));
        }
        container(bar.spacing(12))
            .padding([4, 14])
            .width(Length::Fill)
            .style(theme::panel)
            .into()
    }

    fn pick_view(&self) -> Element<'_, Message> {
        center(
            column![
                text("Photo Codex").size(28.0).font(crate::theme::STRONG),
                text(crate::i18n::tr("Выберите папку Photo Codex: в ней лежат data/, styles/ и models/. Новая папка тоже подойдёт."))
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
    use super::*;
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
            server: ServerCtl::default(),
            modifiers: Modifiers::empty(),
            drops: vec![],
            quit_when_idle: false,
            pending_root: None,
            _menu: None,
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
        let done = pc_core::jobs::wait(&job, Duration::from_secs(5));
        assert_eq!(done.status, pc_core::jobs::JobStatus::Error, "cancelled");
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

    #[tokio::test(flavor = "multi_thread")]
    async fn settings_port_change_restarts_server_and_saves_port() {
        let (_root, ctx, _) = fake_ctx_with_codex();
        let mut state = state_with(ctx.clone());
        let ServerStatus::Running(old) = state.server.start(ctx.app.clone(), 0).await else {
            panic!("server must start");
        };
        let port = {
            let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            socket.local_addr().unwrap().port()
        };
        state.screen = Screen::Settings(SettingsScreen {
            checks: None,
            port: port.to_string(),
        });
        let task = state.update(Message::Settings(settings_screen::Msg::SavePort));
        for message in outputs(task).await {
            let _ = state.update(message);
        }
        assert!(
            matches!(state.server.status(), ServerStatus::Running(addr) if addr.port() == port)
        );
        assert!(server::probe_photo_codex(port).await);
        assert!(!server::probe_photo_codex(old.port()).await);
        assert_eq!(Settings::load(&state.settings_dir).port, port);
        state.server.stop().await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_codex_disables_actions() {
        const CHILD: &str = "PHOTO_CODEX_TEST_NO_CODEX";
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
        let (mut photo, _) = PhotoScreen::new(&ctx, PID.into());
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
        pc_core::jobs::wait(&job, Duration::from_secs(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn root_boot_releases_the_old_server_port() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let server = ServerCtl::default();
        let ServerStatus::Running(addr) = server.start(ctx.app.clone(), 0).await else {
            panic!("server must start");
        };
        let next = pc_core::testing::test_root();
        let booted = stop_then_boot(server.clone(), next.path().to_path_buf())
            .await
            .unwrap();
        assert_eq!(server.status(), ServerStatus::Stopped);
        assert_eq!(booted.app.root.base(), next.path());
        assert!(matches!(
            server.start(booted.app, addr.port()).await,
            ServerStatus::Running(_)
        ));
        server.stop().await;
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
        pc_core::jobs::wait(&job, Duration::from_secs(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mixed_import_shows_both_results_and_one_new_photo() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let inputs = pc_core::testing::test_root();
        let good = inputs.path().join("good.png");
        image::RgbImage::new(4, 4).save(&good).unwrap();
        let bad = inputs.path().join("bad.png");
        std::fs::write(&bad, b"broken").unwrap();
        let before = ctx.app.root.list_photos().unwrap().len();
        let results = photo_codex::service::import_paths(&ctx.app, &[good, bad]).unwrap();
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
    fn menu_gallery_switches_screen() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let mut s = state_with(ctx);
        let _ = s.update(Message::External(External::Menu("styles".into())));
        assert!(matches!(s.screen, Screen::Styles(_)));
        let _ = s.update(Message::External(External::Menu("gallery".into())));
        assert!(matches!(s.screen, Screen::Gallery(_)));
    }
}
