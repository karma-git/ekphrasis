//! Gallery: lazy grid of photos, selection, applying a style (requirement R4, design §6.1).

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};

use ek_core::meta::{PhotoMeta, StyleMeta};
use ek_core::store::current_version;
use iced::keyboard::Modifiers;
use iced::widget::image::Handle;
use iced::widget::{
    button, checkbox, column, container, image, mouse_area, pick_list, responsive, row, scrollable,
    space, text, Column,
};
use iced::{Alignment, ContentFit, Element, Length, Task};

use crate::app::{Message, Route};
use crate::ctx::{blocking, Ctx, Res};
use crate::i18n::choose;
use crate::theme;

pub const CARD_W: f32 = 220.0;
pub const THUMB_H: f32 = 165.0;
pub const CARD_H: f32 = THUMB_H + 54.0;
pub const GAP: f32 = 14.0;
/// Rows drawn above and below the visible ones.
const SPARE_ROWS: usize = 2;

#[derive(Debug, Clone)]
pub enum Msg {
    Reference,
    Relink(String),
    Relinked(Res<()>),
    Post(super::instagram::Msg),
    Loaded(Res<(Vec<PhotoMeta>, Vec<StyleMeta>)>),
    Thumb(String, Res<Handle>),
    Scrolled { y: f32, height: f32 },
    Click(usize),
    Toggle(usize, bool),
    SelectAll(bool),
    Filter(Filter),
    Flag(Option<&'static str>),
    Flagged(Res<()>),
    PickStyle(StyleChoice),
    FromOriginal(bool),
    Apply,
    Applied(Res<Option<String>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleChoice {
    pub id: String,
    pub label: String,
}

impl std::fmt::Display for StyleChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

pub fn kind_label(kind: Option<&str>) -> &'static str {
    match kind {
        Some("script") => crate::i18n::tr("скрипт"),
        Some("lut") => "LUT",
        _ => crate::i18n::tr("генеративный"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Picked,
    Rejected,
    Unflagged,
}

impl std::fmt::Display for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::All => choose("Все фото", "All photos"),
            Self::Picked => choose("Отобранные", "Picked"),
            Self::Rejected => choose("Отклонённые", "Rejected"),
            Self::Unflagged => choose("Без метки", "Unflagged"),
        })
    }
}

fn flag(photo: &PhotoMeta) -> Filter {
    match photo.extra.get("flag").and_then(|v| v.as_str()) {
        Some("pick") => Filter::Picked,
        Some("reject") => Filter::Rejected,
        _ => Filter::Unflagged,
    }
}

fn mark(
    app: &ekphrasis::app::App,
    ids: &BTreeSet<String>,
    value: Option<&str>,
) -> ek_core::Result<()> {
    for id in ids {
        let _guard = app.jobs.locks().try_lock(&app.root, id)?;
        let mut photo = app.root.load_meta(id)?;
        if let Some(value) = value {
            photo.extra.insert("flag".into(), value.into());
        } else {
            photo.extra.remove("flag");
        }
        app.root.save_meta(&photo)?;
    }
    Ok(())
}

#[derive(Default)]
pub struct Gallery {
    post: Option<Box<super::instagram::Post>>,
    pub photos: Vec<PhotoMeta>,
    pub styles: Vec<StyleChoice>,
    pub selected: BTreeSet<String>,
    filter: Filter,
    anchor: Option<usize>,
    style: Option<StyleChoice>,
    from_original: bool,
    thumbs: HashMap<String, Handle>,
    requested: HashSet<String>,
    scroll_y: f32,
    view_h: f32,
    /// Columns at the last layout; set in `view`.
    cols: Cell<usize>,
    pub loaded: bool,
    applying: bool,
}

fn thumb_key(p: &PhotoMeta) -> Option<(String, String)> {
    current_version(p)
        .ok()
        .map(|v| (format!("{}/{}", p.id, v.file), v.file.clone()))
}

pub fn load(ctx: &Ctx) -> Task<Message> {
    let app = ctx.app.clone();
    Task::perform(
        blocking(move || {
            let photos = app.root.list_photos()?;
            let styles = app
                .root
                .list_styles()?
                .into_iter()
                .filter(|s| s.status == "ready")
                .collect();
            Ok((photos, styles))
        }),
        |r| Message::Gallery(Msg::Loaded(r)),
    )
}

impl Gallery {
    pub fn new(ctx: &Ctx) -> (Self, Task<Message>) {
        let g = Self {
            view_h: 900.0,
            ..Self::default()
        };
        g.cols.set(4);
        (g, load(ctx))
    }

    /// Visible photo indices plus spare rows.
    fn visible(&self) -> std::ops::Range<usize> {
        let cols = self.cols.get().max(1);
        let row_h = CARD_H + GAP;
        let first = ((self.scroll_y / row_h).floor() as usize).saturating_sub(SPARE_ROWS);
        let rows = (self.view_h / row_h).ceil() as usize + 2 * SPARE_ROWS + 1;
        let start = (first * cols).min(self.photos.len());
        let end = ((first + rows) * cols).min(self.photos.len());
        start..end
    }

    fn request_thumbs(&mut self, ctx: &Ctx) -> Task<Message> {
        let visible = self.visible();
        let keys: HashSet<_> = visible
            .clone()
            .filter_map(|i| thumb_key(&self.photos[i]))
            .map(|k| k.0)
            .collect();
        self.thumbs.retain(|key, _| keys.contains(key));
        let mut tasks = Vec::new();
        for i in visible {
            let Some((key, file)) = thumb_key(&self.photos[i]) else {
                continue;
            };
            if self.thumbs.contains_key(&key) || !self.requested.insert(key.clone()) {
                continue;
            }
            if let Some(h) = ctx.cache.cached_thumb(&self.photos[i].id, &file) {
                self.requested.remove(&key);
                self.thumbs.insert(key, h);
                continue;
            }
            let (cache, root, pid) = (
                ctx.cache.clone(),
                ctx.app.root.clone(),
                self.photos[i].id.clone(),
            );
            tasks.push(Task::perform(cache.load_thumb(root, pid, file), move |r| {
                Message::Gallery(Msg::Thumb(key.clone(), r))
            }));
        }
        Task::batch(tasks)
    }

    pub fn update(&mut self, ctx: &Ctx, msg: Msg, modifiers: Modifiers) -> Task<Message> {
        match msg {
            Msg::Reference => {
                let app = ctx.app.clone();
                Task::perform(
                    async move {
                        let paths = crate::app::pick_images().await;
                        blocking(move || {
                            paths
                                .iter()
                                .map(|path| ekphrasis::service::reference_photo(&app, path))
                                .collect()
                        })
                        .await
                    },
                    Message::Imported,
                )
            }
            Msg::Relink(id) => {
                let app = ctx.app.clone();
                Task::perform(
                    async move {
                        let Some(file) = rfd::AsyncFileDialog::new()
                            .set_title(crate::i18n::choose("Найти оригинал", "Locate original"))
                            .pick_file()
                            .await
                        else {
                            return Ok(());
                        };
                        let path = file.path().to_owned();
                        blocking(move || app.root.relink(app.jobs.locks(), &id, &path).map(|_| ()))
                            .await
                    },
                    |result| Message::Gallery(Msg::Relinked(result)),
                )
            }
            Msg::Relinked(Ok(())) => load(ctx),
            Msg::Relinked(Err(e)) => Task::done(Message::error(e)),
            Msg::Post(super::instagram::Msg::Open) => {
                let photos = self
                    .photos
                    .iter()
                    .filter(|p| self.selected.contains(&p.id))
                    .cloned()
                    .collect::<Vec<_>>();
                if photos.len() > 20 {
                    return Task::done(Message::warning(crate::i18n::choose(
                        "Для одного поста выберите не больше 20 фото",
                        "Select at most 20 photos for one post",
                    )));
                }
                self.post = Some(Box::new(super::instagram::Post::new(&photos)));
                let token = self.post.as_ref().unwrap().token();
                let root = ctx.app.root.clone();
                Task::perform(
                    blocking(move || {
                        super::instagram::history(&root).map_err(ek_core::Error::BadInput)
                    }),
                    move |r| {
                        Message::Gallery(Msg::Post(super::instagram::Msg::Delivered(
                            token.clone(),
                            Box::new(super::instagram::Msg::History(r)),
                        )))
                    },
                )
            }
            Msg::Post(super::instagram::Msg::Close) => {
                self.post = None;
                Task::none()
            }
            Msg::Post(message) => match self.post.as_mut() {
                Some(post) => post.update(ctx, message),
                None => Task::none(),
            },
            Msg::Loaded(Ok((mut photos, styles))) => {
                if self.filter != Filter::All {
                    photos.retain(|p| flag(p) == self.filter);
                }
                if self
                    .photos
                    .iter()
                    .map(|p| &p.id)
                    .ne(photos.iter().map(|p| &p.id))
                {
                    self.anchor = None;
                }
                self.loaded = true;
                let ids: HashSet<_> = photos.iter().map(|p| p.id.clone()).collect();
                self.selected.retain(|id| ids.contains(id));
                self.photos = photos;
                self.styles = styles
                    .into_iter()
                    .map(|s| StyleChoice {
                        label: format!("{} · {}", s.name, kind_label(s.kind.as_deref())),
                        id: s.id,
                    })
                    .collect();
                if self.style.as_ref().is_none_or(|s| !self.styles.contains(s)) {
                    self.style = self.styles.first().cloned();
                }
                // Changed versions get new keys; drop stale requests.
                let keys: HashSet<_> = self
                    .photos
                    .iter()
                    .filter_map(thumb_key)
                    .map(|k| k.0)
                    .collect();
                self.thumbs.retain(|k, _| keys.contains(k));
                self.requested.retain(|k| keys.contains(k));
                self.request_thumbs(ctx)
            }
            Msg::Loaded(Err(e)) => Task::done(Message::error(e)),
            Msg::Thumb(key, Ok(h)) => {
                self.requested.remove(&key);
                if self
                    .visible()
                    .filter_map(|i| thumb_key(&self.photos[i]))
                    .any(|k| k.0 == key)
                {
                    self.thumbs.insert(key, h);
                }
                Task::none()
            }
            Msg::Thumb(key, Err(e)) => {
                self.requested.remove(&key);
                tracing::warn!("thumb {key}: {e}");
                Task::none()
            }
            Msg::Scrolled { y, height } => {
                self.scroll_y = y;
                self.view_h = height;
                self.request_thumbs(ctx)
            }
            Msg::Click(i) => self.click(i, modifiers),
            Msg::Toggle(i, on) => {
                if let Some(p) = self.photos.get(i) {
                    if on {
                        self.selected.insert(p.id.clone());
                    } else {
                        self.selected.remove(&p.id);
                    }
                    self.anchor = Some(i);
                }
                Task::none()
            }
            Msg::SelectAll(on) => {
                self.select_all(on);
                Task::none()
            }
            Msg::Filter(filter) => {
                self.filter = filter;
                self.selected.clear();
                self.anchor = None;
                self.scroll_y = 0.;
                self.photos.clear();
                self.loaded = false;
                load(ctx)
            }
            Msg::Flag(value) => {
                let (app, ids) = (ctx.app.clone(), self.selected.clone());
                Task::perform(blocking(move || mark(&app, &ids, value)), |r| {
                    Message::Gallery(Msg::Flagged(r))
                })
            }
            Msg::Flagged(result) => match result {
                Ok(()) => load(ctx),
                Err(e) => Task::batch([load(ctx), Task::done(Message::error(e))]),
            },
            Msg::PickStyle(s) => {
                self.style = Some(s);
                Task::none()
            }
            Msg::FromOriginal(v) => {
                self.from_original = v;
                Task::none()
            }
            Msg::Apply => {
                let Some(style) = self.style.clone() else {
                    return Task::none();
                };
                if self.selected.is_empty() {
                    return Task::done(Message::warning(crate::i18n::tr("Выберите фото")));
                }
                self.applying = true;
                let (app, ids, from) = (
                    ctx.app.clone(),
                    self.selected.iter().cloned().collect::<Vec<_>>(),
                    self.from_original,
                );
                Task::perform(
                    blocking(move || {
                        ekphrasis::service::apply_style(&app, &style.id, &ids, &[], from)
                            .map(|a| a.batch_id)
                    }),
                    |r| Message::Gallery(Msg::Applied(r)),
                )
            }
            Msg::Applied(r) => {
                self.applying = false;
                match r {
                    Ok(Some(bid)) => {
                        self.selected.clear();
                        Task::done(Message::Nav(Route::Batch(bid)))
                    }
                    Ok(None) => Task::none(),
                    Err(e) => Task::done(Message::error(e)),
                }
            }
        }
    }

    pub fn select_all(&mut self, on: bool) {
        if on {
            self.selected = self.photos.iter().map(|p| p.id.clone()).collect();
        } else {
            self.selected.clear();
        }
    }

    /// Plain click opens; Cmd toggles; Shift selects a range from the last clicked card.
    pub fn click(&mut self, i: usize, modifiers: Modifiers) -> Task<Message> {
        let Some(p) = self.photos.get(i) else {
            return Task::none();
        };
        if modifiers.shift() {
            let a = self.anchor.unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            for p in &self.photos[lo..=hi] {
                self.selected.insert(p.id.clone());
            }
            return Task::none();
        }
        if modifiers.command() {
            if !self.selected.remove(&p.id) {
                self.selected.insert(p.id.clone());
            }
            self.anchor = Some(i);
            return Task::none();
        }
        self.anchor = Some(i);
        Task::done(Message::Nav(Route::Photo(p.id.clone())))
    }

    pub fn view<'a>(&'a self, ctx: &'a Ctx) -> Element<'a, Message> {
        let open = button(text(crate::i18n::tr("Открыть фото")).size(crate::theme::TEXT))
            .style(theme::primary)
            .padding([8, 16])
            .on_press(Message::OpenFiles);
        let header = row![
            text(crate::i18n::tr("Галерея"))
                .size(crate::theme::TITLE)
                .font(crate::theme::STRONG),
            space::horizontal(),
            button(text(choose("Видео HUD…", "Video HUD…")))
                .style(theme::secondary)
                .on_press(Message::Video(super::photo::hud::video::Msg::Open)),
            button(text(crate::i18n::choose(
                "Пост для Instagram…",
                "Instagram Post…"
            )))
            .style(theme::secondary)
            .on_press(Message::Gallery(Msg::Post(super::instagram::Msg::Open))),
            button(text(crate::i18n::choose(
                "Без копирования…",
                "Reference files…"
            )))
            .style(theme::secondary)
            .on_press(Message::Gallery(Msg::Reference)),
            open
        ]
        .spacing(14)
        .align_y(Alignment::Center);

        let all = !self.photos.is_empty() && self.selected.len() == self.photos.len();
        let bulk: Element<'_, Message> = if self.styles.is_empty() {
            text(crate::i18n::tr(
                "Отредактируйте фото и нажмите «Сохранить как стиль», чтобы применять его пакетно",
            ))
            .style(muted)
            .into()
        } else {
            let apply = button(text(if self.selected.len() > 3 {
                choose("Пробная серия", "Test batch first")
            } else {
                crate::i18n::tr("Применить стиль к выбранным")
            }))
            .style(theme::primary)
            .on_press_maybe(
                (!self.selected.is_empty() && !self.applying && ctx_ready(ctx))
                    .then_some(Message::Gallery(Msg::Apply)),
            );
            row![
                text(crate::trf!(
                    "Выбрано: {}",
                    "Selected: {}",
                    self.selected.len()
                ))
                .style(muted),
                space::horizontal(),
                pick_list(self.styles.as_slice(), self.style.clone(), |s| {
                    Message::Gallery(Msg::PickStyle(s))
                })
                .style(crate::theme::pick)
                .menu_style(crate::theme::menu),
                checkbox(self.from_original)
                    .style(crate::theme::checkbox)
                    .label(crate::i18n::tr("от оригинала"))
                    .on_toggle(|v| Message::Gallery(Msg::FromOriginal(v))),
                apply
            ]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
        };
        let bar = row![
            checkbox(all)
                .style(crate::theme::checkbox)
                .label(crate::i18n::tr("выбрать все"))
                .on_toggle(|v| Message::Gallery(Msg::SelectAll(v))),
            container(bulk).width(Length::Fill)
        ]
        .spacing(16)
        .align_y(Alignment::Center);

        let mark_button = |label: &'static str, flag| {
            button(text(label)).style(theme::secondary).on_press_maybe(
                (!self.selected.is_empty()).then_some(Message::Gallery(Msg::Flag(flag))),
            )
        };
        let triage = row![
            pick_list(
                [
                    Filter::All,
                    Filter::Picked,
                    Filter::Rejected,
                    Filter::Unflagged
                ],
                Some(self.filter),
                |f| Message::Gallery(Msg::Filter(f))
            )
            .style(theme::pick)
            .menu_style(theme::menu),
            mark_button(choose("Отобрать", "Pick"), Some("pick")),
            mark_button(choose("Отклонить", "Reject"), Some("reject")),
            mark_button(choose("Снять метку", "Clear flag"), None),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let body: Element<'_, Message> = if self.loaded && self.photos.is_empty() {
            container(
                text(if self.filter == Filter::All {
                    crate::i18n::tr("Пока пусто — загрузите фотографию.")
                } else {
                    choose("Нет фото с такой меткой", "No matching photos")
                })
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG)
                .style(muted),
            )
            .center(Length::Fill)
            .into()
        } else {
            responsive(move |size| self.grid(ctx, size.width)).into()
        };
        let gallery: Element<'_, Message> = column![
            header,
            text(if cfg!(target_os = "macos") {
                crate::i18n::tr("PNG, JPEG, WebP, HEIC — можно перетащить в окно")
            } else {
                crate::i18n::choose(
                    "PNG, JPEG, WebP — можно перетащить в окно",
                    "PNG, JPEG, WebP — drop files here",
                )
            })
            .style(muted),
            triage,
            bar,
            body
        ]
        .spacing(16)
        .padding([20, 24])
        .into();
        match &self.post {
            Some(post) => crate::app::modal(gallery, post.view()),
            None => gallery,
        }
    }

    fn grid<'a>(&'a self, ctx: &'a Ctx, width: f32) -> Element<'a, Message> {
        let cols = (((width + GAP) / (CARD_W + GAP)).floor() as usize).max(1);
        self.cols.set(cols);
        let rows = self.photos.len().div_ceil(cols);
        let visible = self.visible();
        let row_h = CARD_H + GAP;
        let first_row = visible.start / cols;
        let last_row = visible.end.div_ceil(cols);
        let mut list = Column::new().spacing(GAP);
        if first_row > 0 {
            list = list.push(space().height(first_row as f32 * row_h - GAP));
        }
        for r in first_row..last_row {
            let mut line = row![].spacing(GAP);
            for i in r * cols..((r + 1) * cols).min(self.photos.len()) {
                line = line.push(self.card(ctx, i));
            }
            list = list.push(line);
        }
        if last_row < rows {
            list = list.push(space().height((rows - last_row) as f32 * row_h - GAP));
        }
        scrollable(list.width(Length::Fill))
            .on_scroll(|v| {
                Message::Gallery(Msg::Scrolled {
                    y: v.absolute_offset().y,
                    height: v.bounds().height,
                })
            })
            .height(Length::Fill)
            .into()
    }

    fn card<'a>(&'a self, ctx: &'a Ctx, i: usize) -> Element<'a, Message> {
        let p = &self.photos[i];
        let picture: Element<'_, Message> =
            match thumb_key(p).and_then(|(k, _)| self.thumbs.get(&k)) {
                Some(h) => image(h.clone())
                    .content_fit(ContentFit::Cover)
                    .width(CARD_W)
                    .height(THUMB_H)
                    .border_radius(theme::RADIUS)
                    .into(),
                None => container(space()).width(CARD_W).height(THUMB_H).into(),
            };
        let busy = ctx.app.jobs.photo_busy(&p.id);
        let edits = p.versions.len().saturating_sub(1);
        let info = crate::trf!(
            "{} правок{}",
            "{} edits{}",
            edits,
            if busy { " · ⏳" } else { "" }
        );
        let info = match flag(p) {
            Filter::Picked => format!("✓ {} · {info}", Filter::Picked),
            Filter::Rejected => format!("✕ {} · {info}", Filter::Rejected),
            _ => info,
        };
        let selected = self.selected.contains(&p.id);
        let mut meta = row![
            checkbox(selected)
                .style(crate::theme::checkbox)
                .on_toggle(move |v| Message::Gallery(Msg::Toggle(i, v))),
            column![
                text(p.name.as_str())
                    .size(crate::theme::TEXT)
                    .wrapping(text::Wrapping::None),
                text(info).size(crate::theme::SMALL).style(muted)
            ]
            .width(Length::Fill)
        ];
        if p.extra.contains_key("reference") {
            meta = meta.push(
                button(text(crate::i18n::choose("Связать", "Relink")).size(theme::SMALL))
                    .style(theme::secondary)
                    .on_press(Message::Gallery(Msg::Relink(p.id.clone()))),
            );
        }
        let meta = meta.spacing(8).align_y(Alignment::Center).padding([6, 8]);
        let card = container(column![picture, meta])
            .width(CARD_W)
            .height(CARD_H)
            .clip(true)
            .style(if selected {
                theme::selected
            } else {
                theme::card
            });
        mouse_area(card)
            .on_press(Message::Gallery(Msg::Click(i)))
            .interaction(iced::mouse::Interaction::Pointer)
            .into()
    }
}

fn ctx_ready(_ctx: &Ctx) -> bool {
    true
}

pub fn muted(theme: &iced::Theme) -> text::Style {
    text::Style {
        color: Some(crate::theme::muted(theme)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx, PID};

    fn loaded(ctx: &Ctx) -> Gallery {
        let mut g = Gallery::default();
        g.cols.set(4);
        g.view_h = 900.0;
        let photos = ctx.app.root.list_photos().unwrap();
        let styles = ctx.app.root.list_styles().unwrap();
        let _ = g.update(ctx, Msg::Loaded(Ok((photos, styles))), Modifiers::empty());
        g
    }

    #[test]
    fn filter_clears_hidden_selections_and_limits_select_all_and_drafts() {
        let (_t, ctx) = fake_ctx();
        let mut gallery = loaded(&ctx);
        let ids = BTreeSet::from([PID.to_owned()]);
        mark(&ctx.app, &ids, Some("pick")).unwrap();
        gallery.select_all(true);
        let _ = gallery.update(&ctx, Msg::Filter(Filter::Picked), Modifiers::empty());
        let _ = gallery.update(
            &ctx,
            Msg::Loaded(Ok((ctx.app.root.list_photos().unwrap(), vec![]))),
            Modifiers::empty(),
        );
        assert!(gallery.selected.is_empty());
        gallery.select_all(true);
        assert_eq!(gallery.selected, ids);
        let _ = gallery.update(
            &ctx,
            Msg::Post(crate::screens::instagram::Msg::Open),
            Modifiers::empty(),
        );
        assert_eq!(gallery.post.unwrap().draft.photos.len(), 1);
        mark(&ctx.app, &ids, Some("reject")).unwrap();
        assert_eq!(
            flag(&ctx.app.root.load_meta(PID).unwrap()),
            Filter::Rejected
        );
        mark(&ctx.app, &ids, None).unwrap();
        assert_eq!(
            flag(&ctx.app.root.load_meta(PID).unwrap()),
            Filter::Unflagged
        );
    }

    #[test]
    fn shift_selects_a_range_and_cmd_toggles() {
        let (_t, ctx) = fake_ctx();
        let mut g = loaded(&ctx);
        assert_eq!(g.photos.len(), 3);
        let _ = g.click(0, Modifiers::COMMAND);
        assert_eq!(g.selected.len(), 1);
        let _ = g.click(2, Modifiers::SHIFT);
        assert_eq!(g.selected.len(), 3);
        let _ = g.click(1, Modifiers::COMMAND);
        assert_eq!(g.selected.len(), 2);
        g.select_all(false);
        assert!(g.selected.is_empty());
    }

    #[test]
    fn reload_shows_new_photos_and_forgets_deleted_selection() {
        let (_t, ctx) = fake_ctx();
        let mut g = loaded(&ctx);
        g.select_all(true);
        ctx.app.jobs.delete(PID).unwrap();
        let src = tempfile::tempdir().unwrap();
        let path = src.path().join("new.png");
        ::image::RgbImage::new(4, 3).save(&path).unwrap();
        ekphrasis::service::import_paths(&ctx.app, &[path]).unwrap();
        let g2 = {
            let photos = ctx.app.root.list_photos().unwrap();
            let _ = g.update(&ctx, Msg::Loaded(Ok((photos, vec![]))), Modifiers::empty());
            g
        };
        assert_eq!(g2.photos.len(), 3);
        assert!(!g2.selected.contains(PID));
        assert_eq!(g2.selected.len(), 2);
    }

    #[test]
    fn scrolling_drops_offscreen_handles_and_ignores_late_results() {
        let (_t, ctx) = fake_ctx();
        let mut g = loaded(&ctx);
        let first = g.photos[0].clone();
        g.photos = vec![first; 1000];
        for (i, photo) in g.photos.iter_mut().enumerate() {
            photo.id = format!("{i:012x}");
        }
        let key = thumb_key(&g.photos[0]).unwrap().0;
        let handle = Handle::from_rgba(1, 1, vec![0; 4]);
        let _ = g.update(
            &ctx,
            Msg::Thumb(key.clone(), Ok(handle.clone())),
            Modifiers::empty(),
        );
        assert!(g.thumbs.contains_key(&key));
        let _ = g.update(
            &ctx,
            Msg::Scrolled {
                y: 100.0 * (CARD_H + GAP),
                height: 800.0,
            },
            Modifiers::empty(),
        );
        assert!(!g.thumbs.contains_key(&key));
        let _ = g.update(
            &ctx,
            Msg::Thumb(key.clone(), Ok(handle)),
            Modifiers::empty(),
        );
        assert!(!g.thumbs.contains_key(&key));
    }

    #[test]
    fn cached_thumbnails_reappear_after_scrolling_back_twice() {
        let (_t, ctx) = fake_ctx();
        let mut g = loaded(&ctx);
        let (key, file) = thumb_key(&g.photos[0]).unwrap();
        let pid = g.photos[0].id.clone();
        ctx.cache.thumb(&ctx.app.root, &pid, &file).unwrap();
        // Initial load tasks are not driven by this state-only test.
        g.requested.clear();
        for _ in 0..2 {
            let _ = g.request_thumbs(&ctx);
            assert!(g.thumbs.contains_key(&key));
            g.thumbs.clear();
        }
    }

    #[test]
    #[ignore = "release performance: grid of 1000 photos under 4 ms"]
    fn thousand_photo_grid_under_four_ms() {
        let (_t, ctx) = fake_ctx();
        let mut g = loaded(&ctx);
        g.photos = vec![g.photos[0].clone(); 1000];
        let start = std::time::Instant::now();
        let grid = g.grid(&ctx, 1200.0);
        std::hint::black_box(&grid);
        let elapsed = start.elapsed();
        assert!(elapsed < std::time::Duration::from_millis(4), "{elapsed:?}");
    }

    #[test]
    fn visible_range_follows_scroll() {
        let mut g = Gallery {
            photos: vec![
                PhotoMeta {
                    id: "x".into(),
                    name: "x".into(),
                    created: 0.0,
                    size: (1, 1),
                    current: 0,
                    versions: vec![],
                    extra: Default::default()
                };
                1000
            ],
            view_h: 800.0,
            ..Gallery::default()
        };
        g.cols.set(5);
        let top = g.visible();
        assert_eq!(top.start, 0);
        assert!(top.len() < 60, "{top:?}");
        g.scroll_y = 100.0 * (CARD_H + GAP);
        let mid = g.visible();
        assert_eq!(mid.start, (100 - SPARE_ROWS) * 5);
    }
}
