//! Photo screen: viewer, versions, Codex chat, tools, erase, export (requirements R5–R9).

pub mod erase;
pub mod export;
pub mod hud;
mod material;
mod toolbar;
pub mod tools;
pub mod viewer;

use std::time::Duration;

use iced::keyboard::{self, key, Modifiers};
use iced::widget::{
    button, canvas, column, container, image, pick_list, row, scrollable, space, text, text_editor,
    text_input, tooltip, Row,
};
use iced::{Alignment, ContentFit, Element, Length, Task};
use lumo::app::EditMode;
use lumo_core::jobs::{Job, JobRef, JobStatus};
use lumo_core::meta::PhotoMeta;
use lumo_core::store::version;
use toolbar::FileMenu;

use crate::app::{Message, Route};
use crate::cache::Picture;
use crate::ctx::{blocking, Ctx, Res};
use crate::presets::{Preset, Presets};
use crate::screens::gallery::{kind_label, muted, StyleChoice};
use crate::theme;

/// Long side of the on-screen picture.
pub const PICTURE_SIDE: u32 = 2560;
/// Lines of the job log kept on screen.
const LOG_LINES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    #[serde(rename = "ai")]
    Codex,
    Hud,
    Erase,
    #[serde(other)]
    Tools,
}

impl Tab {
    pub fn usable(self, ctx: &Ctx) -> bool {
        if self != Self::Codex {
            return true;
        }
        let caps = ctx.capabilities();
        caps.supports_edits || caps.supports_image_gen
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(Res<PhotoMeta>),
    Picture(String, u32, Res<(Picture, (u32, u32))>),
    Full(String, u32, Res<Picture>),
    View(viewer::Event),
    Panel(material::Event),
    ThumbReady,
    Original(String, Res<Picture>),
    Show(u32),
    Fit,
    Actual,
    HoldOriginal(bool),
    Tab(Tab),
    Continue,
    Continued(Res<()>),
    FileMenu,
    Delete,
    ConfirmDelete(bool),
    Deleted(Res<()>),
    Prompt(text_editor::Action),
    Preset(Preset),
    LibraryPrompt(String),
    Send,
    Started(String, Res<JobRef>),
    Stop,
    StyleName(String),
    SaveStyle,
    StyleSaved(Res<String>),
    PickStyle(StyleChoice),
    ApplyStyle,
    StyleApplied(Res<Option<String>>),
    Styles(Res<Vec<StyleChoice>>),
    Export(export::Msg),
    Hud(hud::Msg),
    Tools(tools::Msg),
    Erase(erase::Msg),
}

pub struct PhotoScreen {
    pub pid: String,
    pub meta: Option<PhotoMeta>,
    pub shown: u32,
    picture: Option<(u32, Picture)>,
    original: Option<Picture>,
    holding: bool,
    view: viewer::View,
    source: (u32, u32),
    full: Option<(u32, Picture)>,
    full_requested: Option<u32>,
    panel: material::Panel,
    preview_side: u32,
    pub tab: Tab,
    pub prompt: text_editor::Content,
    preset: Preset,
    presets: Presets,
    /// The job this screen started or found running; kept even if the web consumes it.
    pub job: Option<JobRef>,
    pub snapshot: Option<Job>,
    pending_prompt: Option<String>,
    file_menu: FileMenu,
    style_name: String,
    styles: Vec<StyleChoice>,
    style: Option<StyleChoice>,
    pub export: Option<export::Export>,
    hud: hud::Editor,
    pub tools: tools::Tools,
    pub erase: erase::Erase,
}

impl PhotoScreen {
    pub fn new(
        ctx: &Ctx,
        pid: String,
        preset: Preset,
        preferred: Option<Tab>,
    ) -> (Self, Task<Message>) {
        let tab = preferred.unwrap_or(Tab::Codex);
        let job = ctx.app.jobs.get(&pid);
        let snapshot = job.as_ref().map(|j| j.lock().unwrap().clone());
        let presets = Presets::load(&ctx.app.root);
        let prompt = text_editor::Content::with_text(presets.prompt(preset));
        let s = Self {
            pid,
            meta: None,
            shown: 0,
            picture: None,
            original: None,
            holding: false,
            view: viewer::View::default(),
            source: (1, 1),
            full: None,
            full_requested: None,
            panel: material::Panel::local(),
            preview_side: PICTURE_SIDE,
            tab: if tab.usable(ctx) { tab } else { Tab::Tools },
            prompt,
            preset,
            presets,
            job,
            snapshot,
            pending_prompt: None,
            file_menu: FileMenu::Closed,
            style_name: String::new(),
            styles: vec![],
            style: None,
            export: None,
            hud: hud::Editor::default(),
            tools: tools::Tools::default(),
            erase: erase::Erase::default(),
        };
        let task = Task::batch([s.load(ctx), load_styles(ctx)]);
        (s, task)
    }

    fn load(&self, ctx: &Ctx) -> Task<Message> {
        if let Some(form) = &self.export {
            return form.recheck(ctx);
        }
        let (app, pid) = (ctx.app.clone(), self.pid.clone());
        Task::perform(blocking(move || app.root.load_meta(&pid)), |r| {
            Message::Photo(Msg::Loaded(r))
        })
    }

    fn load_picture(&self, ctx: &Ctx, n: u32) -> Task<Message> {
        let Some(meta) = &self.meta else {
            return Task::none();
        };
        let Ok(v) = version(meta, n) else {
            return Task::none();
        };
        let (cache, app, file, side) = (
            ctx.cache.clone(),
            ctx.app.clone(),
            v.file.clone(),
            self.preview_side,
        );
        let pid = self.pid.clone();
        let id = pid.clone();
        Task::perform(
            blocking(move || {
                let size = lumo::service::source_size(&app, &id, n)?;
                Ok((
                    cache.version_picture(&app.root, &id, &file, Some(side))?,
                    size,
                ))
            }),
            move |r| Message::Photo(Msg::Picture(pid, n, r)),
        )
    }

    fn load_original(&self, ctx: &Ctx) -> Task<Message> {
        let Some(v0) = self.meta.as_ref().and_then(|m| m.versions.first()) else {
            return Task::none();
        };
        let (cache, root, file) = (ctx.cache.clone(), ctx.app.root.clone(), v0.file.clone());
        let pid = self.pid.clone();
        let id = pid.clone();
        Task::perform(
            blocking(move || cache.version_picture(&root, &id, &file, Some(PICTURE_SIDE))),
            move |r| Message::Photo(Msg::Original(pid, r)),
        )
    }

    pub fn busy(&self, ctx: &Ctx) -> bool {
        // photo_busy briefly takes the photo lock. Don't race the Tools save
        // for that lock on the first redraw after Create.
        self.prompt_locked()
            || self.hud.saving
            || self.tools.busy
            || ctx.app.jobs.photo_busy(&self.pid)
    }

    fn prompt_locked(&self) -> bool {
        self.pending_prompt.is_some() || self.running()
    }

    fn can_edit(&self, ctx: &Ctx) -> bool {
        let capabilities = ctx.capabilities();
        match self.preset.mode() {
            EditMode::Prompt => capabilities.supports_edits,
            EditMode::Generate => capabilities.supports_image_gen,
        }
    }

    pub fn running(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|j| j.status == JobStatus::Running)
    }

    pub fn next_n(&self) -> u32 {
        self.meta
            .as_ref()
            .and_then(|m| m.versions.iter().map(|v| v.n).max())
            .map_or(0, |n| n + 1)
    }

    /// Jobs or disk changed: reread meta and the job snapshot.
    pub fn refresh(&mut self, ctx: &Ctx) -> Task<Message> {
        let was_running = self.running();
        if self.job.is_none() {
            self.job = ctx.app.jobs.get(&self.pid);
        }
        self.snapshot = self.job.as_ref().map(|j| j.lock().unwrap().clone());
        if was_running && !self.running() {
            return self.finish_job(ctx);
        }
        self.load(ctx)
    }

    fn finish_job(&mut self, ctx: &Ctx) -> Task<Message> {
        if let Some(job) = &self.snapshot {
            if job.status == JobStatus::Error {
                let error = job.message.clone();
                return Task::batch([self.load(ctx), self.edit_failed(error)]);
            }
            if self.export.is_none() {
                if let Some(n) = job.n {
                    self.shown = n;
                }
            }
            if self.pending_prompt.take().is_some() {
                self.preset = Preset::Custom;
            }
            self.tools.reset();
            self.erase.reset();
        }
        self.load(ctx)
    }

    fn edit_failed(&mut self, error: String) -> Task<Message> {
        if let Some(p) = self.pending_prompt.take() {
            self.prompt = text_editor::Content::with_text(&p);
        }
        Task::done(Message::error(error))
    }

    pub fn update(&mut self, ctx: &Ctx, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Panel(event) => {
                self.panel.update(event);
                Task::none()
            }
            Msg::Loaded(Ok(meta)) if meta.id != self.pid => Task::none(),
            Msg::Picture(ref pid, ..)
            | Msg::Full(ref pid, ..)
            | Msg::Original(ref pid, ..)
            | Msg::Started(ref pid, ..)
                if pid != &self.pid =>
            {
                Task::none()
            }
            Msg::Loaded(result) if self.export.is_some() => {
                // Don't let a refresh switch to another version or leave the
                // editor. Reload the latest metadata when the form closes.
                self.export
                    .as_mut()
                    .unwrap()
                    .check_meta(result.as_ref().ok());
                Task::none()
            }
            Msg::Loaded(Ok(meta)) => {
                let first = self.meta.is_none();
                let changed = self.meta.as_ref() != Some(&meta);
                if first {
                    self.shown = meta.current;
                    self.style_name = crate::trf!(
                        "Стиль {}",
                        "Style {}",
                        meta.name
                            .rsplit_once('.')
                            .map_or(meta.name.as_str(), |(s, _)| s)
                    );
                }
                if version(&meta, self.shown).is_err() {
                    self.shown = meta.current;
                }
                self.meta = Some(meta);
                if !changed && !first {
                    return Task::none();
                }
                let mut tasks = vec![];
                for v in &self.meta.as_ref().unwrap().versions {
                    if ctx.cache.cached_thumb(&self.pid, &v.file).is_none() {
                        tasks.push(Task::perform(
                            ctx.cache.clone().load_thumb(
                                ctx.app.root.clone(),
                                self.pid.clone(),
                                v.file.clone(),
                            ),
                            |_| Message::Photo(Msg::ThumbReady),
                        ));
                    }
                }
                if self.picture.as_ref().is_none_or(|(n, _)| *n != self.shown) {
                    tasks.push(self.load_picture(ctx, self.shown));
                }
                if first {
                    tasks.push(self.load_original(ctx));
                }
                tasks.push(self.open_tab(ctx));
                Task::batch(tasks)
            }
            Msg::Loaded(Err(e)) => Task::batch([
                Task::done(Message::error(e)),
                Task::done(Message::Nav(Route::Gallery)),
            ]),
            Msg::Picture(_, n, Ok((p, size))) => {
                if n == self.shown {
                    if let Some(form) = &mut self.export {
                        form.set_preview(n, &p);
                    }
                    self.source = size;
                    self.picture = Some((n, p));
                }
                Task::none()
            }
            Msg::Original(_, Ok(p)) => {
                self.original = Some(p);
                Task::none()
            }
            Msg::Picture(_, _, Err(e)) | Msg::Original(_, Err(e)) => Task::done(Message::error(e)),
            Msg::Show(n) => self.show(ctx, n),
            Msg::Fit => {
                self.view.reset();
                Task::none()
            }
            Msg::Actual => {
                self.view.reset();
                self.view
                    .update(viewer::Event::Toggle, self.viewer_source());
                self.load_full(ctx)
            }
            Msg::View(event) => {
                self.view.update(event, self.viewer_source());
                if self.view.zoom > 1.0 {
                    self.load_full(ctx)
                } else {
                    Task::none()
                }
            }
            Msg::Full(_, n, result) => {
                if self.full_requested == Some(n) {
                    self.full_requested = None;
                }
                match result {
                    Ok(picture) if n == self.shown || n == 0 => {
                        self.full = Some((n, picture));
                        Task::none()
                    }
                    Ok(_) => Task::none(),
                    Err(error) => Task::done(Message::error(error)),
                }
            }
            Msg::ThumbReady => Task::none(),
            Msg::HoldOriginal(on) => {
                self.holding = on;
                if self.view.zoom > 1.0 {
                    self.load_full(ctx)
                } else {
                    Task::none()
                }
            }
            Msg::Tab(tab) => {
                self.tab = tab;
                self.holding = false;
                self.open_tab(ctx)
            }
            Msg::Continue => {
                let (jobs, pid, n) = (ctx.app.jobs.clone(), self.pid.clone(), self.shown);
                Task::perform(blocking(move || jobs.set_current(&pid, n)), |r| {
                    Message::Photo(Msg::Continued(r))
                })
            }
            Msg::Continued(r) => match r {
                Ok(()) => self.load(ctx),
                Err(e) => Task::done(Message::error(e)),
            },
            Msg::FileMenu => self.set_menu(if self.file_menu == FileMenu::Closed {
                FileMenu::Open
            } else {
                FileMenu::Closed
            }),
            Msg::Delete if self.file_menu == FileMenu::Open && !self.busy(ctx) => {
                self.set_menu(FileMenu::Confirm)
            }
            Msg::ConfirmDelete(true) if self.file_menu == FileMenu::Confirm && !self.busy(ctx) => {
                self.file_menu = FileMenu::Closed;
                let (jobs, pid) = (ctx.app.jobs.clone(), self.pid.clone());
                Task::perform(blocking(move || jobs.delete(&pid)), |r| {
                    Message::Photo(Msg::Deleted(r))
                })
            }
            Msg::Delete | Msg::ConfirmDelete(_) => self.set_menu(FileMenu::Closed),
            Msg::Deleted(r) => match r {
                Ok(()) => Task::done(Message::Nav(Route::Gallery)),
                Err(e) => Task::done(Message::error(e)),
            },
            Msg::Prompt(action) => {
                if !action.is_edit() {
                    self.prompt.perform(action);
                    return Task::none();
                }
                if self.prompt_locked() {
                    return Task::none();
                }
                // Tuning a preset keeps image generation. Replacing the whole
                // draft should behave like typing a fresh, ordinary edit.
                let replaced = self.preset != Preset::Custom
                    && self
                        .prompt
                        .selection()
                        .is_some_and(|s| s == self.prompt.text());
                self.prompt.perform(action);
                if replaced || self.prompt.is_empty() {
                    self.preset = Preset::Custom;
                }
                Task::none()
            }
            Msg::Preset(_) | Msg::LibraryPrompt(_) if self.prompt_locked() => Task::none(),
            Msg::Preset(preset) => {
                self.preset = preset;
                self.prompt = text_editor::Content::with_text(self.presets.prompt(preset));
                Task::none()
            }
            Msg::LibraryPrompt(text) => {
                self.preset = Preset::Custom;
                self.prompt = text_editor::Content::with_text(&text);
                self.prompt
                    .perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
                Task::none()
            }
            Msg::Send => self.send(ctx),
            Msg::Started(_, Ok(job)) => {
                self.snapshot = Some(job.lock().unwrap().clone());
                self.job = Some(job);
                self.tab = Tab::Codex;
                // A fast provider may finish before the start message reaches the UI.
                if !self.running() {
                    return self.finish_job(ctx);
                }
                Task::none()
            }
            Msg::Started(_, Err(e)) => self.edit_failed(e),
            Msg::Stop => {
                ctx.app.jobs.cancel(&self.pid);
                Task::none()
            }
            Msg::StyleName(s) => {
                self.style_name = s;
                Task::none()
            }
            Msg::SaveStyle => {
                let (app, name, pid) = (ctx.app.clone(), self.style_name.clone(), self.pid.clone());
                Task::perform(
                    blocking(move || {
                        let style = app.styles.create_photo(&name, &pid)?;
                        lumo::service::start_compile(&app, &style.id)?;
                        Ok(style.id)
                    }),
                    |r| Message::Photo(Msg::StyleSaved(r)),
                )
            }
            Msg::StyleSaved(r) => match r {
                Ok(sid) => Task::done(Message::Nav(Route::Style(sid))),
                Err(e) => Task::done(Message::error(e)),
            },
            Msg::Styles(Ok(styles)) => {
                if self.style.as_ref().is_none_or(|s| !styles.contains(s)) {
                    self.style = styles.first().cloned();
                }
                self.styles = styles;
                Task::none()
            }
            Msg::Styles(Err(e)) => Task::done(Message::error(e)),
            Msg::PickStyle(s) => {
                self.style = Some(s);
                Task::none()
            }
            Msg::ApplyStyle => {
                let Some(style) = self.style.clone() else {
                    return Task::none();
                };
                let (app, pid) = (ctx.app.clone(), self.pid.clone());
                Task::perform(
                    blocking(move || {
                        lumo::service::apply_style(&app, &style.id, &[pid], &[], false)
                            .map(|a| a.batch_id)
                    }),
                    |r| Message::Photo(Msg::StyleApplied(r)),
                )
            }
            Msg::StyleApplied(r) => match r {
                Ok(Some(bid)) => Task::done(Message::Nav(Route::Batch(bid))),
                Ok(None) => Task::none(),
                Err(e) => Task::done(Message::error(e)),
            },
            Msg::Export(m) => {
                self.file_menu = FileMenu::Closed;
                export::update(self, ctx, m)
            }
            Msg::Hud(m) => hud::update(self, ctx, m),
            Msg::Tools(m) => {
                let next = self.next_n();
                self.tools.update(ctx, &self.pid, self.shown, next, m)
            }
            Msg::Erase(m) => {
                let next = self.next_n();
                let t = self.erase.update(ctx, &self.pid, self.shown, next, m);
                if std::mem::take(&mut self.erase.started) {
                    self.tab = Tab::Codex;
                    return Task::batch([t, self.refresh(ctx)]);
                }
                t
            }
        }
    }

    fn open_tab(&mut self, ctx: &Ctx) -> Task<Message> {
        let Some(meta) = self.meta.as_ref() else {
            return Task::none();
        };
        match self.tab {
            Tab::Hud => self.hud.open(ctx, meta, self.shown, self.picture.as_ref()),
            Tab::Tools => self.tools.open(ctx, &self.pid, self.shown),
            Tab::Erase => self.erase.open(ctx, &self.pid, self.shown),
            Tab::Codex => Task::none(),
        }
    }

    fn show(&mut self, ctx: &Ctx, n: u32) -> Task<Message> {
        if self.export.is_some() || self.meta.as_ref().is_none_or(|m| version(m, n).is_err()) {
            return Task::none();
        }
        self.shown = n;
        self.view.reset();
        self.full = None;
        self.full_requested = None;
        self.tools.reset();
        self.erase.reset();
        Task::batch([self.load_picture(ctx, n), self.open_tab(ctx)])
    }

    /// Previous or next version in the list (Cmd+[ and Cmd+]).
    pub fn step_version(&mut self, ctx: &Ctx, delta: i32) -> Task<Message> {
        let Some(meta) = &self.meta else {
            return Task::none();
        };
        let Some(i) = meta.versions.iter().position(|v| v.n == self.shown) else {
            return Task::none();
        };
        let j = i as i64 + i64::from(delta);
        match meta.versions.get(j.max(0) as usize) {
            Some(v) if j >= 0 => self.show(ctx, v.n),
            _ => Task::none(),
        }
    }

    fn send(&mut self, ctx: &Ctx) -> Task<Message> {
        let prompt = self.prompt.text().trim().to_owned();
        if prompt.is_empty() || self.busy(ctx) {
            return Task::none();
        }
        let mode = self.preset.mode();
        if !self.can_edit(ctx) {
            return Task::done(Message::error(ctx.unavailable(mode.role()).into()));
        }
        self.pending_prompt = Some(prompt.clone());
        self.prompt = text_editor::Content::new();
        let (app, pid, n) = (ctx.app.clone(), self.pid.clone(), self.shown);
        let id = pid.clone();
        Task::perform(
            blocking(move || app.start_edit_with_mode(&id, &prompt, Some(n), mode)),
            move |r| Message::Photo(Msg::Started(pid, r)),
        )
    }

    /// Keys not captured by a text field.
    pub fn key(
        &mut self,
        ctx: &Ctx,
        key: &keyboard::Key,
        modifiers: Modifiers,
        pressed: bool,
    ) -> Option<Task<Message>> {
        if pressed
            && self.tab == Tab::Tools
            && self.file_menu == FileMenu::Closed
            && self.panel.key(key)
        {
            return Some(Task::none());
        }
        if pressed && matches!(key, keyboard::Key::Named(key::Named::Tab)) {
            return Some(self.move_focus(modifiers.shift(), ctx));
        }
        if self.file_menu != FileMenu::Closed && pressed {
            return Some(if matches!(key, keyboard::Key::Named(key::Named::Escape)) {
                self.set_menu(FileMenu::Closed)
            } else {
                Task::none()
            });
        }
        match key.as_ref() {
            keyboard::Key::Named(key::Named::Space) if self.tab == Tab::Codex => {
                self.holding = pressed;
                Some(Task::none())
            }
            keyboard::Key::Character("[") if modifiers.command() && pressed => {
                Some(self.step_version(ctx, -1))
            }
            keyboard::Key::Character("]") if modifiers.command() && pressed => {
                Some(self.step_version(ctx, 1))
            }
            _ => None,
        }
    }

    pub fn view<'a>(&'a self, ctx: &'a Ctx) -> Element<'a, Message> {
        let Some(meta) = &self.meta else {
            return container(text(crate::i18n::tr("Загрузка…")).style(muted))
                .center(Length::Fill)
                .into();
        };
        let Ok(viewed) = version(meta, self.shown) else {
            return text(crate::i18n::tr("Нет версий")).into();
        };
        let busy = self.busy(ctx);
        let stage: Element<'_, Message> = match (&self.export, self.tab) {
            (Some(form), _) => form.preview(self),
            (_, Tab::Hud) => self.hud.stage(),
            (_, Tab::Tools) => self.tools.stage(self.panel.zoom()),
            (_, Tab::Erase) => self.erase.stage(),
            (_, Tab::Codex) => self.viewer(),
        };

        let compact = self.tab == Tab::Tools;
        let left = move |stage: Element<'a, Message>| {
            column![
                container(stage)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(theme::stage),
                self.versions(ctx, meta)
            ]
            .spacing(if compact { 6 } else { 10 })
            .padding(if compact { [2, 10] } else { [12, 16] })
        };

        let tabs_for_panel = move || {
            row![
                tab_button("✦ AI", Tab::Codex, self.tab),
                tab_button("PS5", Tab::Hud, self.tab),
                tab_button(crate::i18n::tr("✂ Инструменты"), Tab::Tools, self.tab),
                tab_button(
                    if compact {
                        crate::i18n::choose("Стереть", "Erase")
                    } else {
                        crate::i18n::tr("🧽 Стереть и фон")
                    },
                    Tab::Erase,
                    self.tab,
                ),
            ]
            .spacing(6)
            .wrap()
        };
        if compact && self.panel.mode.is_some() && self.export.is_none() {
            let overlay = iced::widget::responsive(move |size| {
                self.panel.overlay(
                    size,
                    &self.tools,
                    column![
                        tabs_for_panel(),
                        self.tools.pane(self.shown, self.next_n(), busy, true)
                    ]
                    .spacing(8)
                    .into(),
                )
            });
            let body = left(export::focus::editor(
                iced::widget::stack![stage, overlay].into(),
            ));
            return self.with_toolbar(body.into(), meta, viewed, busy);
        }
        let pane: Element<'_, Message> = match self.tab {
            Tab::Hud => self.hud.pane(Some(self.next_n()), busy),
            Tab::Codex => self.codex_pane(ctx, meta, busy),
            Tab::Tools => self.tools.pane(self.shown, self.next_n(), busy, false),
            Tab::Erase => self.erase.pane(ctx, self.next_n(), busy),
        };
        let side = container(
            column![tabs_for_panel(), pane]
                .spacing(12)
                .padding(if compact { 10 } else { 14 }),
        )
        .width(if compact { 304 } else { 390 })
        .height(Length::Fill)
        .style(theme::panel);

        let body = row![left(stage).width(Length::Fill), side].height(Length::Fill);
        self.with_toolbar(body.into(), meta, viewed, busy)
    }

    fn viewer_source(&self) -> iced::Size {
        let (w, h) = if self.holding {
            self.meta.as_ref().map_or(self.source, |m| m.size)
        } else {
            self.source
        };
        iced::Size::new(w as f32, h as f32)
    }

    pub fn resize(&mut self, ctx: &Ctx, width: f32) -> Task<Message> {
        let side = (width * 2.0).clamp(1.0, 4096.0) as u32;
        if side == self.preview_side {
            return Task::none();
        }
        self.preview_side = side;
        self.load_picture(ctx, self.shown)
    }

    #[cfg(any(test, target_os = "macos"))]
    pub fn pinch(&mut self, ctx: &Ctx, delta: f32, point: iced::Point) -> Task<Message> {
        let bounds = self.view.bounds.get();
        if self.tab != Tab::Codex || !bounds.contains(point) {
            return Task::none();
        }
        let local = iced::Point::new(point.x - bounds.x, point.y - bounds.y);
        self.update(
            ctx,
            Msg::View(viewer::Event::Zoom(local, (1.0 + delta).max(0.01))),
        )
    }

    fn load_full(&mut self, ctx: &Ctx) -> Task<Message> {
        let n = if self.holding { 0 } else { self.shown };
        if self.full_requested == Some(n)
            || self.full.as_ref().is_some_and(|(current, _)| *current == n)
        {
            return Task::none();
        }
        let Some(meta) = &self.meta else {
            return Task::none();
        };
        let Ok(v) = version(meta, n) else {
            return Task::none();
        };
        let (cache, root, file) = (ctx.cache.clone(), ctx.app.root.clone(), v.file.clone());
        self.full_requested = Some(n);
        let pid = self.pid.clone();
        let id = pid.clone();
        Task::perform(
            blocking(move || cache.version_picture(&root, &id, &file, None)),
            move |result| Message::Photo(Msg::Full(pid, n, result)),
        )
    }

    fn viewer(&self) -> Element<'_, Message> {
        let n = if self.holding { 0 } else { self.shown };
        let preview = if self.holding {
            self.original.as_ref()
        } else {
            self.picture
                .as_ref()
                .filter(|(version, _)| *version == n)
                .map(|(_, p)| p)
        };
        let picture = if self.view.zoom > 1.0 {
            self.full
                .as_ref()
                .filter(|(current, _)| *current == n)
                .map(|(_, p)| p)
                .or(preview)
        } else {
            preview
        };
        match picture {
            Some(picture) => canvas(viewer::Viewer {
                picture,
                source: self.viewer_source(),
                view: &self.view,
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
            None => container(text(crate::i18n::tr("Загрузка…")).style(muted))
                .center(Length::Fill)
                .into(),
        }
    }

    fn versions<'a>(&'a self, ctx: &'a Ctx, meta: &'a PhotoMeta) -> Element<'a, Message> {
        let (width, height, strip_height, fit) = if self.tab == Tab::Tools {
            (54, 36, 64, ContentFit::Contain)
        } else {
            (72, 54, 96, ContentFit::Cover)
        };
        let mut strip = Row::new().spacing(8);
        for v in &meta.versions {
            let label = text(format!("v{}", v.n)).size(crate::theme::SMALL);
            let thumb: Element<'_, Message> = match ctx.cache.cached_thumb(&self.pid, &v.file) {
                Some(h) => image(h).content_fit(fit).width(width).height(height).into(),
                None => container(space()).width(width).height(height).into(),
            };
            let style = if v.n == self.shown {
                theme::selected
            } else if v.n == meta.current {
                theme::current
            } else {
                theme::card
            };
            let card = button(
                container(column![thumb, label].spacing(2).align_x(Alignment::Center))
                    .padding(4)
                    .style(style),
            )
            .style(theme::flat)
            .padding(0)
            .on_press(Message::Photo(Msg::Show(v.n)));
            let tip = v
                .prompt
                .clone()
                .unwrap_or_else(|| crate::i18n::tr("Оригинал").into());
            strip = strip.push(tooltip(
                card,
                container(text(tip).size(crate::theme::SMALL))
                    .padding(6)
                    .style(theme::card),
                tooltip::Position::Top,
            ));
        }
        scrollable(strip)
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .height(strip_height)
            .into()
    }

    fn codex_pane<'a>(
        &'a self,
        ctx: &'a Ctx,
        meta: &'a PhotoMeta,
        busy: bool,
    ) -> Element<'a, Message> {
        let illustration = self.preset != Preset::Custom;
        let role = self.preset.mode().role();
        let provider = ctx.app.providers.provider(role);
        let can_edit = self.can_edit(ctx);
        let mut history = column![].spacing(10);
        let branch = lumo_core::store::version_chain(meta, self.shown).unwrap_or_default();
        let mut any = false;
        for v in branch.iter().filter(|v| v.prompt.is_some()) {
            any = true;
            let parent = match v.parent {
                Some(p) if p + 1 != v.n => crate::trf!(" (от v{p})", " (from v{p})"),
                _ => String::new(),
            };
            let seconds = v
                .seconds
                .map_or(String::new(), |s| crate::trf!(" · {s} с", " · {s} s"));
            history = history.push(
                column![
                    container(text(v.prompt.clone().unwrap_or_default()).size(crate::theme::TEXT))
                        .padding(8)
                        .style(theme::bubble),
                    row![
                        button(text(format!("v{}", v.n)).size(12.0))
                            .style(theme::flat)
                            .padding(0)
                            .on_press(Message::Photo(Msg::Show(v.n))),
                        text(format!("{parent} · {}{seconds}", v.reply))
                            .size(12.0)
                            .style(muted)
                    ]
                    .spacing(4)
                ]
                .spacing(4),
            );
        }
        if let Some(job) = &self.snapshot {
            history = history.push(job_view(job));
        }
        let history = (any || self.snapshot.is_some()).then(|| {
            scrollable(history.padding([0, 6]))
                .height(Length::Fill)
                .anchor_bottom()
        });

        let show_preset = illustration && !self.prompt_locked();
        let editor = text_editor(&self.prompt)
            .style(crate::theme::editor)
            .placeholder(crate::i18n::tr(
                "Например: убери провода с неба и сделай закат теплее",
            ))
            .padding(10)
            .height(if history.is_none() {
                Length::Fill
            } else if show_preset {
                Length::Fixed(165.0)
            } else {
                Length::Fixed(90.0)
            })
            .on_action(|a| Message::Photo(Msg::Prompt(a)))
            .key_binding(|kp| {
                if kp.modifiers.command()
                    && matches!(kp.key.as_ref(), keyboard::Key::Named(key::Named::Enter))
                {
                    Some(text_editor::Binding::Custom(Message::Photo(Msg::Send)))
                } else {
                    text_editor::Binding::from_key_press(kp)
                }
            });
        let mut illustrations = Row::new().spacing(6);
        for preset in Preset::ART {
            illustrations = illustrations.push(
                button(text(preset.label()).size(12.0))
                    .style(theme::chosen_chip(self.preset == preset))
                    .on_press_maybe(
                        (!self.prompt_locked()).then_some(Message::Photo(Msg::Preset(preset))),
                    ),
            );
        }
        let mut presets = Row::new().spacing(6);
        for (name, body) in &self.presets.others {
            presets = presets.push(
                button(text(crate::i18n::tr(name)).size(12.0))
                    .style(theme::chip)
                    .on_press_maybe(
                        (!self.prompt_locked())
                            .then(|| Message::Photo(Msg::LibraryPrompt(body.clone()))),
                    ),
            );
        }
        let presets = (!self.presets.others.is_empty()).then(|| {
            scrollable(presets).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(3).scroller_width(3),
            ))
        });
        let send: Element<'_, Message> = if self.running() {
            button(text(crate::i18n::tr("Остановить")))
                .style(theme::danger)
                .on_press(Message::Photo(Msg::Stop))
                .into()
        } else {
            let shortcut = if cfg!(target_os = "macos") {
                "⌘↵"
            } else {
                "Ctrl+Enter"
            };
            let action = match self.preset {
                Preset::GtaVi => crate::i18n::choose("Создать постер", "Create poster"),
                Preset::Ghibli | Preset::Shibuya => crate::i18n::choose("Нарисовать", "Illustrate"),
                Preset::Custom => crate::i18n::choose("Редактировать", "Edit"),
            };
            let label = format!("{action} v{} → v{}   {shortcut}", self.shown, self.next_n());
            let b = button(text(label)).style(theme::primary).on_press_maybe(
                (!busy && can_edit && !self.prompt.is_empty()).then_some(Message::Photo(Msg::Send)),
            );
            if can_edit {
                busy_tip(b, busy)
            } else {
                tip(b, ctx.unavailable(role))
            }
        };

        let hint = if can_edit {
            crate::trf!(
                "Фото и запрос получит {provider}",
                "Photo and prompt go to {provider}"
            )
        } else {
            ctx.unavailable(role).to_owned()
        };
        let preset_info = row![
            text(hint)
                .size(theme::SMALL)
                .style(muted)
                .width(Length::Fill),
            show_preset.then(|| {
                button(text(Preset::Custom.label()).size(12.0))
                    .style(theme::secondary)
                    .on_press(Message::Photo(Msg::Preset(Preset::Custom)))
            }),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let mut stylebox = column![].spacing(8);
        if meta.current != 0 {
            stylebox = stylebox.push(
                row![
                    text_input(crate::i18n::tr("Название стиля"), &self.style_name)
                        .style(crate::theme::input)
                        .on_input(|s| Message::Photo(Msg::StyleName(s))),
                    tip(
                        button(text(crate::i18n::tr("Сохранить как стиль")))
                            .style(theme::secondary)
                            .on_press_maybe(
                                (!self.style_name.trim().is_empty()
                                    && ctx.capabilities().supports_recipes)
                                    .then_some(Message::Photo(Msg::SaveStyle))
                            ),
                        &crate::trf!(
                            "Сохранить цепочку правок v0 → v{} как стиль для пакетной обработки",
                            "Save edits v0 → v{} as a style for batch processing",
                            meta.current
                        ),
                    )
                ]
                .spacing(8),
            );
        }
        if !self.styles.is_empty() {
            stylebox = stylebox.push(
                row![
                    pick_list(self.styles.as_slice(), self.style.clone(), |s| {
                        Message::Photo(Msg::PickStyle(s))
                    })
                    .style(crate::theme::pick)
                    .menu_style(crate::theme::menu)
                    .width(Length::Fill),
                    button(text(crate::i18n::tr("Применить стиль")))
                        .style(theme::secondary)
                        .on_press_maybe((!busy).then_some(Message::Photo(Msg::ApplyStyle)))
                ]
                .spacing(8),
            );
        }
        column![
            history,
            (!can_edit).then(|| export::focus::button(
                "photo-ai-setup",
                Message::Nav(Route::Settings),
                button(text(crate::i18n::choose("Настроить ИИ", "Set up AI")))
                    .style(theme::secondary)
            )),
            illustrations.wrap(),
            preset_info,
            editor,
            presets,
            send,
            stylebox
        ]
        .spacing(10)
        .into()
    }
}

pub fn load_styles(ctx: &Ctx) -> Task<Message> {
    let app = ctx.app.clone();
    Task::perform(
        blocking(move || {
            Ok(app
                .root
                .list_styles()?
                .into_iter()
                .filter(|s| s.status == "ready")
                .map(|s| StyleChoice {
                    label: format!("{} · {}", s.name, kind_label(s.kind.as_deref())),
                    id: s.id,
                })
                .collect())
        }),
        |r| Message::Photo(Msg::Styles(r)),
    )
}

fn tab_button(label: &str, tab: Tab, active: Tab) -> Element<'_, Message> {
    let id = match tab {
        Tab::Codex => "photo-ai",
        Tab::Hud => "photo-hud",
        Tab::Tools => "photo-tools",
        Tab::Erase => "photo-erase",
    };
    export::focus::button(
        id,
        Message::Photo(Msg::Tab(tab)),
        button(text(label).size(crate::theme::TEXT))
            .padding([5, if active == Tab::Tools { 5 } else { 8 }])
            .style(theme::tab(tab == active)),
    )
}

/// Job status with the live log (requirement R6.3).
pub fn job_view(job: &Job) -> Element<'_, Message> {
    let elapsed = (lumo_core::store::now() - job.started).max(0.0) as u64;
    let head = match job.status {
        JobStatus::Running => crate::trf!("⏳ {} {} с", "⏳ {} {} s", job.title, elapsed),
        JobStatus::Done => format!("✓ {}", job.message),
        JobStatus::Error => format!("✖ {}", job.message),
    };
    let start = job.log.len().saturating_sub(LOG_LINES);
    let log = job.log[start..].join("\n");
    container(
        column![
            text(head).size(crate::theme::TEXT),
            scrollable(
                text(log)
                    .size(crate::theme::SMALL)
                    .font(iced::Font::MONOSPACE)
            )
            .height(Length::Shrink)
            .anchor_bottom()
        ]
        .spacing(6),
    )
    .padding(10)
    .max_height(260)
    .width(Length::Fill)
    .style(theme::card)
    .into()
}

pub fn tip<'a>(content: impl Into<Element<'a, Message>>, tip: &str) -> Element<'a, Message> {
    tooltip(
        content,
        container(text(tip.to_owned()).size(crate::theme::SMALL))
            .padding(6)
            .style(theme::card),
        tooltip::Position::Bottom,
    )
    .into()
}

/// Disabled buttons on a busy photo explain why (requirement R5.6).
pub fn busy_tip<'a>(content: impl Into<Element<'a, Message>>, busy: bool) -> Element<'a, Message> {
    if busy {
        tip(content, lumo_core::error::BUSY_MESSAGE)
    } else {
        content.into()
    }
}

pub fn confirm_bar<'a>(question: &'a str, yes: Message, no: Message) -> Element<'a, Message> {
    container(
        row![
            text(question),
            space::horizontal(),
            button(text(crate::i18n::tr("Отмена")))
                .style(theme::secondary)
                .on_press(no),
            button(text(crate::i18n::tr("Удалить")))
                .style(theme::danger)
                .on_press(yes),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([8, 14])
    .style(theme::banner(theme::BannerKind::Warning))
    .into()
}

/// Seconds tick is needed while a job runs.
pub fn ticking(screen: &PhotoScreen) -> bool {
    screen.running()
}

pub const TICK: Duration = Duration::from_secs(1);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx_with_codex, PID};

    fn opened(ctx: &Ctx) -> PhotoScreen {
        let (mut s, _) = PhotoScreen::new(ctx, PID.into(), Preset::default(), None);
        let meta = ctx.app.root.load_meta(PID).unwrap();
        let _ = s.update(ctx, Msg::Loaded(Ok(meta)));
        s
    }

    fn wait_job(s: &PhotoScreen) -> Job {
        lumo_core::jobs::wait(s.job.as_ref().unwrap(), Duration::from_secs(10))
    }

    #[test]
    fn create_marks_the_photo_busy_before_the_save_task_starts() {
        let (_temp, ctx, _) = fake_ctx_with_codex();
        let mut screen = opened(&ctx);
        let _ = screen.update(&ctx, Msg::Tab(Tab::Tools));
        let _ = screen.update(&ctx, Msg::Tools(tools::Msg::Slider(0, 0.5)));
        assert!(!screen.busy(&ctx));
        let _pending = screen.update(&ctx, Msg::Tools(tools::Msg::Apply));
        assert!(screen.busy(&ctx));
        let _ = screen.update(
            &ctx,
            Msg::Tools(tools::Msg::Applied(Err("cancelled".into()))),
        );
        assert!(!screen.busy(&ctx));
    }

    #[test]
    fn poster_edits_survive_refresh_and_a_failed_start_but_can_be_replaced() {
        use text_editor::{Action, Edit, Motion};
        let (_t, ctx, _) = fake_ctx_with_codex();
        let mut s = opened(&ctx);
        let _ = s.update(&ctx, Msg::Prompt(Action::Move(Motion::DocumentEnd)));
        let _ = s.update(&ctx, Msg::Prompt(Action::Edit(Edit::Insert('!'))));
        let draft = s.prompt.text();
        assert!(draft.ends_with('!'));
        let _ = s.update(&ctx, Msg::Loaded(Ok(ctx.app.root.load_meta(PID).unwrap())));
        assert_eq!(s.prompt.text(), draft);
        assert_eq!(s.preset, Preset::GtaVi);
        let _ = s.update(&ctx, Msg::Send);
        let _ = s.update(
            &ctx,
            Msg::Started(crate::testing::OTHER.into(), Err("other photo".into())),
        );
        assert!(s.prompt_locked());
        let _ = s.update(&ctx, Msg::Started(PID.into(), Err("offline".into())));
        assert_eq!(s.prompt.text(), draft);
        assert_eq!(s.preset, Preset::GtaVi);

        let _ = s.update(&ctx, Msg::Prompt(Action::SelectAll));
        let _ = s.update(&ctx, Msg::Prompt(Action::Edit(Edit::Insert('a'))));
        assert_eq!(s.prompt.text(), "a");
        assert_eq!(s.preset, Preset::Custom);
        let _ = s.update(&ctx, Msg::Preset(Preset::GtaVi));
        assert_eq!(s.preset, Preset::GtaVi);
        let _ = s.update(&ctx, Msg::Preset(Preset::Custom));
        assert!(s.prompt.is_empty());
        assert_eq!(s.preset, Preset::Custom);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn edit_shows_log_then_new_version() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = Duration::from_millis(200);
        let mut s = opened(&ctx);
        assert_eq!(s.shown, 3);
        let _ = s.update(&ctx, Msg::LibraryPrompt("сделай теплее".into()));
        let job = ctx
            .app
            .start_edit(PID, &s.prompt.text(), Some(s.shown))
            .unwrap();
        let _ = s.update(&ctx, Msg::Started(PID.into(), Ok(job)));
        assert!(s.running());
        assert!(s.busy(&ctx));
        // The web may consume the finished job; the screen still sees its result.
        let done = wait_job(&s);
        ctx.app.jobs.remove_finished(PID, s.job.as_ref().unwrap());
        assert_eq!(done.status, JobStatus::Done, "{:?}", done.log);
        let _ = s.refresh(&ctx);
        assert!(!s.running());
        assert_eq!(s.shown, done.n.unwrap());
        assert!(done.log.iter().any(|l| l.contains("fake")));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stop_cancels_and_keeps_the_prompt_on_error() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = Duration::from_secs(5);
        let mut s = opened(&ctx);
        let before = ctx.app.root.load_meta(PID).unwrap().versions.len();
        s.pending_prompt = Some("убери провода".into());
        let job = ctx.app.start_edit(PID, "убери провода", Some(3)).unwrap();
        let _ = s.update(&ctx, Msg::Started(PID.into(), Ok(job)));
        let _ = s.update(&ctx, Msg::Stop);
        let done = wait_job(&s);
        assert_eq!(done.status, JobStatus::Error);
        let _ = s.refresh(&ctx);
        assert_eq!(s.prompt.text().trim(), "убери провода");
        assert_eq!(ctx.app.root.load_meta(PID).unwrap().versions.len(), before);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn other_photo_can_be_edited_while_one_runs() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = Duration::from_millis(300);
        let a = ctx.app.start_edit(PID, "a", None).unwrap();
        let b = ctx
            .app
            .start_edit(crate::testing::OTHER, "b", None)
            .unwrap();
        assert_eq!(a.lock().unwrap().status, JobStatus::Running);
        assert_eq!(b.lock().unwrap().status, JobStatus::Running);
        lumo_core::jobs::wait(&a, Duration::from_secs(5));
        lumo_core::jobs::wait(&b, Duration::from_secs(5));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn busy_photo_refuses_continue_and_delete() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = Duration::from_millis(500);
        let mut s = opened(&ctx);
        let job = ctx.app.start_edit(PID, "a", None).unwrap();
        let _ = s.update(&ctx, Msg::Started(PID.into(), Ok(job)));
        assert!(s.busy(&ctx));
        let err = ctx.app.jobs.delete(PID).unwrap_err();
        assert_eq!(err.to_string(), lumo_core::error::BUSY_MESSAGE);
        assert!(ctx.app.jobs.set_current(PID, 1).is_err());
        wait_job(&s);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pinch_requests_full_pixels_only_inside_the_viewer() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let mut screen = opened(&ctx);
        screen.view.bounds.set(iced::Rectangle::new(
            iced::Point::new(10.0, 20.0),
            iced::Size::new(800.0, 600.0),
        ));
        let _ = screen.pinch(&ctx, 0.5, iced::Point::ORIGIN);
        assert_eq!(screen.view.zoom, 1.0);
        assert!(screen.full_requested.is_none());
        let _ = screen.pinch(&ctx, 0.5, iced::Point::new(400.0, 300.0));
        assert_eq!(screen.view.zoom, 1.5);
        assert_eq!(screen.full_requested, Some(screen.shown));
        let _ = screen.update(&ctx, Msg::Fit);
        assert_eq!(screen.view.zoom, 1.0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn late_image_from_another_photo_is_ignored() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let mut screen = opened(&ctx);
        let picture = Picture {
            handle: iced::widget::image::Handle::from_rgba(1, 1, vec![0; 4]),
            width: 1,
            height: 1,
        };
        let _ = screen.update(
            &ctx,
            Msg::Picture(
                crate::testing::OTHER.into(),
                screen.shown,
                Ok((picture, (1, 1))),
            ),
        );
        assert!(screen.picture.is_none());
        let other = ctx.app.root.load_meta(crate::testing::OTHER).unwrap();
        let _ = screen.update(&ctx, Msg::Loaded(Ok(other)));
        assert_eq!(screen.meta.as_ref().unwrap().id, PID);
    }

    #[test]
    fn browsing_a_branch_and_cancelling_delete_preserve_the_current_version() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        ctx.app.jobs.set_current(PID, 2).unwrap();
        let before = ctx.app.root.load_meta(PID).unwrap();
        let mut s = opened(&ctx);
        assert_eq!(s.shown, 2);
        let _ = s.update(&ctx, Msg::Show(3));
        for tab in [Tab::Tools, Tab::Erase, Tab::Codex, Tab::Hud] {
            let _ = s.update(&ctx, Msg::Tab(tab));
            let _ = s.update(&ctx, Msg::Loaded(Ok(before.clone())));
            let meta = s.meta.as_ref().unwrap();
            let viewed = version(meta, s.shown).unwrap();
            assert_eq!(
                toolbar::version_label(viewed),
                crate::i18n::choose("v3 от v1", "v3 from v1")
            );
            assert_eq!(meta.current, 2);
        }
        for escape in [true, false] {
            let _ = s.update(&ctx, Msg::FileMenu);
            let _ = s.update(&ctx, Msg::Delete);
            assert!(s.file_menu == FileMenu::Confirm);
            if escape {
                s.key(
                    &ctx,
                    &keyboard::Key::Named(key::Named::Escape),
                    Modifiers::NONE,
                    true,
                );
            } else {
                let _ = s.update(&ctx, Msg::ConfirmDelete(false));
            }
            assert!(s.file_menu == FileMenu::Closed);
            assert_eq!(s.shown, 3);
            assert_eq!(ctx.app.root.load_meta(PID).unwrap(), before);
        }
    }

    #[test]
    fn version_steps_and_space_hold() {
        let (_t, ctx, _) = fake_ctx_with_codex();
        let mut s = opened(&ctx);
        let order: Vec<u32> = s
            .meta
            .as_ref()
            .unwrap()
            .versions
            .iter()
            .map(|v| v.n)
            .collect();
        let i = order.iter().position(|n| *n == s.shown).unwrap();
        let _ = s.step_version(&ctx, -1);
        assert_eq!(s.shown, order[i - 1]);
        let _ = s.step_version(&ctx, 1);
        assert_eq!(s.shown, order[i]);
        let space = keyboard::Key::Named(key::Named::Space);
        s.key(&ctx, &space, Modifiers::empty(), true);
        assert!(s.holding);
        s.key(&ctx, &space, Modifiers::empty(), false);
        assert!(!s.holding);
    }
}
