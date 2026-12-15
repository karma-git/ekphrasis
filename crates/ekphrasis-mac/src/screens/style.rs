//! One style: references, mode, LUT, settings, compile log, apply (requirements R10.3–R10.7, R11).

use std::collections::BTreeSet;
use std::path::PathBuf;

use ek_core::meta::{PhotoMeta, StyleMeta};
use ek_styles::service::Settings;
use iced::widget::image::Handle;
use iced::widget::{
    button, checkbox, column, container, image, radio, row, scrollable, slider, space, text,
    text_editor, text_input, Column, Row,
};
use iced::{Alignment, ContentFit, Element, Length, Task};

use crate::app::{Message, Route};
use crate::ctx::{blocking, Ctx, Res};
use crate::screens::gallery::muted;
use crate::screens::styles::status_label;
use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Script,
    Lut,
    Generative,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Kind::Script => "script",
            Kind::Lut => "lut",
            Kind::Generative => "generative",
        }
    }
    fn from(s: Option<&str>) -> Option<Self> {
        match s {
            Some("script") => Some(Kind::Script),
            Some("lut") => Some(Kind::Lut),
            Some("generative") => Some(Kind::Generative),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Loaded {
    pub style: StyleMeta,
    pub script: Option<String>,
    pub has_lut: bool,
    pub log: Vec<String>,
    pub images: Vec<(String, Handle)>,
    pub photos: Vec<PhotoMeta>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(Res<Box<Loaded>>),
    Kind(Kind),
    Done(Res<()>),
    Recompile,
    Bake,
    SaveLut,
    Delete,
    ConfirmDelete(bool),
    Deleted(Res<()>),
    Harmonize(bool),
    Strength(f64),
    Qa(bool),
    Threshold(String),
    Attempts(String),
    SaveSettings,
    Toggle(String, bool),
    SelectAll(bool),
    FromOriginal(bool),
    AddFiles,
    FilesPicked(Vec<PathBuf>),
    Run,
    Ran(Res<Option<String>>),
    ShowScript(bool),
    Duplicate,
    Duplicated(Res<String>),
    Edit(bool),
    EditName(String),
    EditSteps(text_editor::Action),
    SaveEdit,
    Edited(Res<bool>),
}

fn wrap(m: Msg) -> Message {
    Message::Style(m)
}

pub struct StyleScreen {
    pub sid: String,
    pub data: Option<Loaded>,
    pub settings: Settings,
    threshold: String,
    attempts: String,
    pub chosen: BTreeSet<String>,
    files: Vec<PathBuf>,
    from_original: bool,
    edit_on_load: bool,
    confirm_delete: bool,
    show_script: bool,
    working: bool,
    /// Name and steps being edited; `None` when the editor is closed.
    editing: Option<(String, text_editor::Content)>,
}

pub fn load(ctx: &Ctx, sid: &str) -> Task<Message> {
    let (app, cache, sid) = (ctx.app.clone(), ctx.cache.clone(), sid.to_owned());
    Task::perform(
        blocking(move || {
            let style = app.root.load_style(&sid)?;
            let dir = app.root.style_dir(&sid)?;
            let mut images = vec![];
            let names = [
                style.ref_before.clone().map(|f| (f, crate::i18n::tr("до"))),
                style
                    .ref_after
                    .clone()
                    .map(|f| (f, crate::i18n::tr("после (эталон)"))),
                style
                    .sample
                    .clone()
                    .filter(|_| style.ref_before.is_none())
                    .map(|f| (f, crate::i18n::tr("тестовое изображение"))),
                dir.join("style_test.png").is_file().then(|| {
                    (
                        "style_test.png".to_owned(),
                        crate::i18n::tr("результат рецепта"),
                    )
                }),
            ];
            for (file, label) in names.into_iter().flatten() {
                if let Ok(p) = cache.picture(&dir.join(&file), 640) {
                    images.push((label.to_owned(), p.handle));
                }
            }
            Ok(Loaded {
                // Only a valid recipe enables script mode; generative styles also have style.json.
                script: app
                    .styles
                    .recipe(&sid)
                    .ok()
                    .and_then(|_| std::fs::read_to_string(dir.join("style.json")).ok()),
                has_lut: dir.join("style.cube").is_file(),
                log: app.styles.log_lines(&sid),
                photos: app.root.list_photos()?,
                images,
                style,
            })
        }),
        |r| wrap(Msg::Loaded(r.map(Box::new))),
    )
}

impl StyleScreen {
    pub fn new(ctx: &Ctx, sid: String) -> (Self, Task<Message>) {
        let t = load(ctx, &sid);
        (
            Self {
                sid,
                data: None,
                settings: Settings::default(),
                threshold: "7".into(),
                attempts: "2".into(),
                chosen: BTreeSet::new(),
                files: vec![],
                from_original: false,
                edit_on_load: false,
                confirm_delete: false,
                show_script: false,
                working: false,
                editing: None,
            },
            t,
        )
    }

    pub fn tweak_batch(&mut self, ids: Vec<String>, from_original: bool) {
        self.chosen = ids.into_iter().collect();
        self.from_original = from_original;
        self.edit_on_load = true;
    }

    pub fn refresh(&self, ctx: &Ctx) -> Task<Message> {
        load(ctx, &self.sid)
    }

    pub fn update(&mut self, ctx: &Ctx, msg: Msg) -> Task<Message> {
        let (app, sid) = (ctx.app.clone(), self.sid.clone());
        match msg {
            Msg::Loaded(Ok(d)) => {
                if self.data.is_none() {
                    self.settings = Settings::from_style(&d.style).normalized();
                    self.threshold = self.settings.qa_threshold.to_string();
                    self.attempts = self.settings.qa_attempts.to_string();
                }
                self.data = Some(*d);
                if std::mem::take(&mut self.edit_on_load) {
                    return self.update(ctx, Msg::Edit(true));
                }
                Task::none()
            }
            Msg::Loaded(Err(e)) => Task::batch([
                Task::done(Message::error(e)),
                Task::done(Message::Nav(Route::Styles)),
            ]),
            Msg::Kind(k) if !self.data.as_ref().is_some_and(|d| kind_allowed(k, d)) => Task::none(),
            Msg::Kind(k) => Task::perform(
                blocking(move || app.styles.set_kind(&sid, k.key()).map(|_| ())),
                |r| wrap(Msg::Done(r)),
            ),
            Msg::Done(r) => {
                self.working = false;
                match r {
                    Ok(()) => load(ctx, &self.sid),
                    Err(e) => Task::done(Message::error(e)),
                }
            }
            Msg::Recompile => {
                if !ctx.capabilities().supports_recipes {
                    return Task::done(Message::error(
                        ctx.unavailable(ek_codex::runner::Role::Vision).into(),
                    ));
                }
                Task::perform(
                    blocking(move || ekphrasis::service::start_compile(&app, &sid)),
                    |r| wrap(Msg::Done(r)),
                )
            }
            Msg::Bake => {
                self.working = true;
                Task::perform(
                    async move {
                        ekphrasis::service::bake_lut(&app, &sid)
                            .await
                            .map_err(crate::ctx::text)
                    },
                    |r| wrap(Msg::Done(r)),
                )
            }
            Msg::SaveLut => {
                let Some(d) = &self.data else {
                    return Task::none();
                };
                let name = ekphrasis::service::lut_filename(&d.style);
                let src = app.root.style_dir(&sid).map(|d| d.join("style.cube"));
                Task::perform(
                    async move {
                        let src = src.map_err(crate::ctx::text)?;
                        let Some(file) = rfd::AsyncFileDialog::new()
                            .set_file_name(&name)
                            .save_file()
                            .await
                        else {
                            return Ok(());
                        };
                        let dst = file.path().to_path_buf();
                        blocking(move || app.root.write_export(&dst, &std::fs::read(src)?, true))
                            .await
                    },
                    |r| wrap(Msg::Done(r)),
                )
            }
            Msg::Delete => {
                self.confirm_delete = true;
                Task::none()
            }
            Msg::ConfirmDelete(false) => {
                self.confirm_delete = false;
                Task::none()
            }
            Msg::ConfirmDelete(true) => {
                self.confirm_delete = false;
                Task::perform(
                    blocking(move || ekphrasis::service::delete_style(&app, &sid)),
                    |r| wrap(Msg::Deleted(r)),
                )
            }
            Msg::Deleted(r) => match r {
                Ok(()) => Task::done(Message::Nav(Route::Styles)),
                Err(e) => Task::done(Message::error(e)),
            },
            Msg::Duplicate => {
                let name = self.data.as_ref().map_or_else(String::new, |d| {
                    crate::trf!("{name} (копия)", "{name} (copy)", name = d.style.name)
                });
                Task::perform(
                    blocking(move || Ok(app.styles.duplicate(&sid, &name)?.id)),
                    |r| wrap(Msg::Duplicated(r)),
                )
            }
            Msg::Duplicated(r) => match r {
                Ok(id) => Task::done(Message::Nav(Route::Style(id))),
                Err(e) => Task::done(Message::error(e)),
            },
            Msg::Edit(false) => {
                self.editing = None;
                Task::none()
            }
            Msg::Edit(true) => {
                if let Some(d) = &self.data {
                    self.editing = Some((
                        d.style.name.clone(),
                        text_editor::Content::with_text(&d.style.steps.join("\n")),
                    ));
                }
                Task::none()
            }
            Msg::EditName(v) => {
                if let Some((name, _)) = &mut self.editing {
                    *name = v;
                }
                Task::none()
            }
            Msg::EditSteps(a) => {
                if let Some((_, steps)) = &mut self.editing {
                    steps.perform(a);
                }
                Task::none()
            }
            Msg::SaveEdit => {
                let (Some((name, steps)), Some(d)) = (&self.editing, &self.data) else {
                    return Task::none();
                };
                let text = steps.text();
                let new: Vec<_> = text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .collect();
                if !ctx.capabilities().supports_recipes
                    && new != d.style.steps.iter().map(String::as_str).collect::<Vec<_>>()
                {
                    return Task::done(Message::error(
                        ctx.unavailable(ek_codex::runner::Role::Vision).into(),
                    ));
                }
                let name = name.clone();
                self.working = true;
                Task::perform(
                    blocking(move || ekphrasis::service::edit_style(&app, &sid, &name, &text)),
                    |r| wrap(Msg::Edited(r)),
                )
            }
            Msg::Edited(r) => {
                self.working = false;
                match r {
                    Ok(_) => {
                        self.editing = None;
                        load(ctx, &self.sid)
                    }
                    Err(e) => Task::done(Message::error(e)),
                }
            }
            Msg::Harmonize(v) => {
                self.settings.harmonize = v;
                Task::none()
            }
            Msg::Strength(v) => {
                self.settings.harmonize_strength = (v * 20.0).round() / 20.0;
                Task::none()
            }
            Msg::Qa(v) => {
                self.settings.qa = v;
                Task::none()
            }
            Msg::Threshold(s) => {
                self.threshold = s;
                Task::none()
            }
            Msg::Attempts(s) => {
                self.attempts = s;
                Task::none()
            }
            Msg::SaveSettings => {
                let parse = |s: &str, lo: u8, hi: u8| {
                    s.trim()
                        .parse::<u8>()
                        .ok()
                        .filter(|v| (lo..=hi).contains(v))
                };
                let (Some(t), Some(a)) =
                    (parse(&self.threshold, 1, 10), parse(&self.attempts, 1, 4))
                else {
                    return Task::done(Message::warning(crate::i18n::tr(
                        "Порог — от 1 до 10, попыток — от 1 до 4",
                    )));
                };
                self.settings.qa_threshold = t;
                self.settings.qa_attempts = a;
                let settings = self.settings.clone();
                Task::perform(
                    blocking(move || {
                        ekphrasis::service::set_style_settings(&app, &sid, settings).map(|_| ())
                    }),
                    |r| wrap(Msg::Done(r)),
                )
            }
            Msg::Toggle(pid, on) => {
                if on {
                    self.chosen.insert(pid);
                } else {
                    self.chosen.remove(&pid);
                }
                Task::none()
            }
            Msg::SelectAll(on) => {
                self.chosen = if on {
                    self.data
                        .iter()
                        .flat_map(|d| d.photos.iter().map(|p| p.id.clone()))
                        .collect()
                } else {
                    BTreeSet::new()
                };
                Task::none()
            }
            Msg::FromOriginal(v) => {
                self.from_original = v;
                Task::none()
            }
            Msg::AddFiles => {
                Task::perform(crate::app::pick_images(), |f| wrap(Msg::FilesPicked(f)))
            }
            Msg::FilesPicked(f) => {
                self.files = f;
                Task::none()
            }
            Msg::Run => {
                self.working = true;
                let (ids, files, from) = (
                    self.chosen.iter().cloned().collect::<Vec<_>>(),
                    self.files.clone(),
                    self.from_original,
                );
                Task::perform(
                    blocking(move || {
                        let files = ekphrasis::service::read_files(&files)?;
                        ekphrasis::service::apply_style(&app, &sid, &ids, &files, from)
                            .map(|a| a.batch_id)
                    }),
                    |r| wrap(Msg::Ran(r)),
                )
            }
            Msg::Ran(r) => {
                self.working = false;
                match r {
                    Ok(Some(bid)) => {
                        self.files.clear();
                        self.chosen.clear();
                        Task::done(Message::Nav(Route::Batch(bid)))
                    }
                    Ok(None) => Task::done(Message::warning(crate::i18n::tr(
                        "Новые файлы не загрузились",
                    ))),
                    Err(e) => Task::done(Message::error(e)),
                }
            }
            Msg::ShowScript(v) => {
                self.show_script = v;
                Task::none()
            }
        }
    }

    pub fn view<'a>(&'a self, ctx: &'a Ctx) -> Element<'a, Message> {
        let Some(d) = &self.data else {
            return container(text(crate::i18n::tr("Загрузка…")).style(muted))
                .center(Length::Fill)
                .into();
        };
        let s = &d.style;
        let compiling = s.status == "compiling";
        let mut head = row![
            button(text(crate::i18n::tr("← Стили")))
                .style(theme::flat)
                .on_press(Message::Nav(Route::Styles)),
            text(s.name.as_str())
                .size(crate::theme::TITLE)
                .font(crate::theme::STRONG),
            text(status_label(s)).style(muted),
            space::horizontal()
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        if !compiling {
            head = head.push(crate::screens::photo::tip(
                button(text(crate::i18n::tr("Перекомпилировать")))
                    .style(theme::secondary)
                    .on_press_maybe(
                        ctx.capabilities()
                            .supports_recipes
                            .then_some(wrap(Msg::Recompile)),
                    ),
                if ctx.capabilities().supports_recipes {
                    crate::i18n::tr("Заново скомпилировать стиль через ИИ")
                } else {
                    ctx.unavailable(ek_codex::runner::Role::Vision)
                },
            ));
        }
        if !compiling {
            head = head.push(crate::screens::photo::tip(
                button(text(crate::i18n::tr("Дублировать")))
                    .style(theme::secondary)
                    .on_press(wrap(Msg::Duplicate)),
                crate::i18n::tr("Копия со скриптом и LUT; её можно менять, оригинал не трогается"),
            ));
        }
        head = head.push(
            button(text(crate::i18n::tr("Удалить")))
                .style(theme::danger)
                .on_press(wrap(Msg::Delete)),
        );

        let mut refs = Row::new().spacing(12);
        for (label, h) in &d.images {
            refs = refs.push(
                column![
                    image(h.clone())
                        .content_fit(ContentFit::Contain)
                        .width(220)
                        .height(165),
                    text(label.as_str()).size(crate::theme::SMALL).style(muted)
                ]
                .spacing(4),
            );
        }
        let mut body = Column::new().spacing(14).push(refs);
        let mut steps = column![text(crate::i18n::tr("Шаги"))
            .size(crate::theme::HEADING)
            .font(crate::theme::STRONG)]
        .spacing(4);
        for (i, step) in s.steps.iter().enumerate() {
            steps = steps.push(text(format!("{}. {step}", i + 1)));
        }
        body = body.push(steps);
        body = body.push(self.edit_view(compiling));
        if let Some(from) = s.extra.get("forked_from") {
            if let (Some(id), Some(name)) = (
                from.get("id").and_then(|v| v.as_str()),
                from.get("name").and_then(|v| v.as_str()),
            ) {
                body = body.push(
                    row![
                        text(crate::i18n::tr("Копия стиля")).size(12.0).style(muted),
                        button(text(name.to_owned()).size(12.0))
                            .style(theme::flat)
                            .padding(0)
                            .on_press(Message::Nav(Route::Style(id.to_owned()))),
                    ]
                    .spacing(6),
                );
            }
        }
        if let Some(src) = s.extra.get("source") {
            let name = src
                .get("photo_name")
                .and_then(|v| v.as_str())
                .unwrap_or(crate::i18n::tr("фото"));
            let ver = src
                .get("version")
                .map(|v| v.to_string())
                .unwrap_or_default();
            if let Some(pid) = src.get("photo").and_then(|v| v.as_str()) {
                body = body.push(
                    row![
                        text(crate::i18n::tr("Из фото")).size(12.0).style(muted),
                        button(text(name.to_owned()).size(12.0))
                            .style(theme::flat)
                            .padding(0)
                            .on_press(Message::Nav(Route::Photo(pid.to_owned()))),
                        text(crate::trf!("версия v{ver}", "version v{ver}"))
                            .size(12.0)
                            .style(muted)
                    ]
                    .spacing(6),
                );
            }
        }
        if s.status == "ready" {
            let kind = Kind::from(s.kind.as_deref());
            let mut kinds = column![text(crate::i18n::tr("Как применяется"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG)]
            .spacing(6);
            let script = d.script.is_some();
            kinds = kinds.push(kind_radio(
                crate::i18n::tr("⚡ рецепт style.json — локально, секунды, одинаково на всех фото"),
                Kind::Script,
                kind,
                script,
            ));
            kinds = kinds.push(kind_radio(
                crate::i18n::tr(
                    "🎛 только LUT — чистый цвет/тон без зерна, виньетки и кропа; мгновенно",
                ),
                Kind::Lut,
                kind,
                d.has_lut,
            ));
            kinds = kinds.push(kind_radio(
                crate::i18n::tr("🎨 Генерация по эталону и описанию"),
                Kind::Generative,
                kind,
                ctx.capabilities().supports_image_gen,
            ));
            body = body.push(kinds);
            if script || d.has_lut {
                let lut: Element<'_, Message> = if d.has_lut {
                    let mae = s
                        .extra
                        .get("lut")
                        .and_then(|l| l.get("mae"))
                        .map(|m| {
                            crate::trf!(
                                " · отличие от полного скрипта ≈ {m}/255 (зерно, виньетка)",
                                " · difference from full script ≈ {m}/255 (grain, vignette)"
                            )
                        })
                        .unwrap_or_default();
                    row![
                        button(text(crate::i18n::tr("⬇ Сохранить LUT (.cube)…")))
                            .style(theme::secondary)
                            .on_press(wrap(Msg::SaveLut)),
                        text(crate::trf!(
                            "для Lightroom / Photoshop / DaVinci / ffmpeg{mae}",
                            "for Lightroom / Photoshop / DaVinci / ffmpeg{mae}"
                        ))
                        .size(crate::theme::SMALL)
                        .style(muted)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .into()
                } else {
                    let err = s
                        .extra
                        .get("lut")
                        .and_then(|l| l.get("error"))
                        .and_then(|e| e.as_str())
                        .unwrap_or("");
                    row![
                        button(text(crate::i18n::tr("Запечь LUT из рецепта")))
                            .style(theme::secondary)
                            .on_press_maybe((!self.working).then_some(wrap(Msg::Bake))),
                        text(err.to_owned()).size(crate::theme::SMALL).style(muted)
                    ]
                    .spacing(10)
                    .into()
                };
                body = body.push(lut);
            }
            if kind == Some(Kind::Generative) {
                body = body.push(self.settings_view(s));
            }
            if !s.summary.is_empty() {
                body = body.push(text(s.summary.as_str()));
            }
            body = body.push(
                column![
                    text(crate::i18n::tr("Описание стиля для ИИ")).size(crate::theme::TEXT),
                    text(s.brief.as_str()).size(12.0).style(muted)
                ]
                .spacing(4),
            );
            if let Some(code) = &d.script {
                body = body.push(
                    checkbox(self.show_script)
                        .style(crate::theme::checkbox)
                        .label(crate::i18n::tr("Показать style.json"))
                        .on_toggle(|v| wrap(Msg::ShowScript(v))),
                );
                if self.show_script {
                    body = body.push(
                        container(
                            text(code.as_str())
                                .font(iced::Font::MONOSPACE)
                                .size(crate::theme::SMALL),
                        )
                        .padding(10)
                        .style(theme::card),
                    );
                }
            }
        }
        if compiling || !d.log.is_empty() {
            let start = d.log.len().saturating_sub(200);
            body = body.push(
                container(
                    column![
                        text(if compiling {
                            crate::i18n::tr("⏳ Компиляция…")
                        } else {
                            crate::i18n::tr("Журнал компиляции")
                        })
                        .size(crate::theme::TEXT),
                        text(d.log[start..].join("\n"))
                            .font(iced::Font::MONOSPACE)
                            .size(crate::theme::SMALL)
                    ]
                    .spacing(6),
                )
                .padding(10)
                .width(Length::Fill)
                .style(theme::card),
            );
        }
        let mut left = column![head];
        if self.confirm_delete {
            left = left.push(crate::screens::photo::confirm_bar(
                crate::i18n::tr("Удалить стиль?"),
                wrap(Msg::ConfirmDelete(true)),
                wrap(Msg::ConfirmDelete(false)),
            ));
        }
        let left = left
            .push(scrollable(body.padding([0, 8])).height(Length::Fill))
            .spacing(14);
        row![left.width(Length::Fill), self.apply_view(d)]
            .spacing(20)
            .padding([20, 24])
            .into()
    }

    fn edit_view(&self, compiling: bool) -> Element<'_, Message> {
        let Some((name, steps)) = &self.editing else {
            return button(text(crate::i18n::tr("Изменить имя и шаги")))
                .style(theme::flat)
                .padding(0)
                .on_press_maybe((!compiling).then_some(wrap(Msg::Edit(true))))
                .into();
        };
        container(
            column![
                text_input(crate::i18n::tr("Название"), name)
                    .style(crate::theme::input)
                    .on_input(|v| wrap(Msg::EditName(v))),
                text_editor(steps)
                    .style(crate::theme::editor)
                    .height(140)
                    .placeholder(crate::i18n::tr("По одному шагу на строку"))
                    .on_action(|a| wrap(Msg::EditSteps(a))),
                text(crate::i18n::tr("ИИ заново скомпилирует изменённые шаги."))
                    .size(crate::theme::SMALL)
                    .style(muted),
                row![
                    button(text(crate::i18n::tr("Сохранить")))
                        .style(theme::primary)
                        .on_press_maybe((!self.working).then_some(wrap(Msg::SaveEdit))),
                    button(text(crate::i18n::tr("Отмена")))
                        .style(theme::secondary)
                        .on_press(wrap(Msg::Edit(false))),
                ]
                .spacing(8),
            ]
            .spacing(8),
        )
        .padding(10)
        .style(theme::card)
        .into()
    }

    fn settings_view<'a>(&'a self, s: &'a StyleMeta) -> Element<'a, Message> {
        let st = &self.settings;
        let mut col = column![
            text(crate::i18n::tr("Стабильность серии")).size(crate::theme::HEADING).font(crate::theme::STRONG),
            checkbox(st.harmonize).style(crate::theme::checkbox).label(crate::i18n::tr("🎚 гармонизация цвета: после генерации подтянуть тон и цвет к эталону (детерминированно)")).on_toggle(|v| wrap(Msg::Harmonize(v))),
            row![
                text(crate::i18n::tr("сила")).width(80),
                slider(0.0..=1.0, st.harmonize_strength, |v| wrap(Msg::Strength(v))).step(0.05),
                text(format!("{:.2}", st.harmonize_strength)).width(44)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(crate::i18n::tr("выше = ровнее серия, но сильнее «перекрашивает» сцены с другой палитрой")).size(crate::theme::SMALL).style(muted),
            checkbox(st.qa).style(crate::theme::checkbox).label(crate::i18n::tr("🧐 Проверка ИИ по шкале 1–10 и повторная генерация с учётом замечаний")).on_toggle(|v| wrap(Msg::Qa(v))),
            row![
                text(crate::i18n::tr("принимать от")),
                text_input("7", &self.threshold).style(crate::theme::input).on_input(|s| wrap(Msg::Threshold(s))).width(50),
                text(crate::i18n::tr("/ 10, попыток максимум")),
                text_input("2", &self.attempts).style(crate::theme::input).on_input(|s| wrap(Msg::Attempts(s))).width(50),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            button(text(crate::i18n::tr("Сохранить настройки"))).style(theme::secondary).on_press(wrap(Msg::SaveSettings)),
        ]
        .spacing(8);
        if s.ref_after.is_none() {
            col = col.push(text(crate::i18n::tr("У стиля нет эталонной пары — гармонизация не применяется, судья оценивает только по описанию.")).size(crate::theme::SMALL).style(muted));
        }
        col.into()
    }

    fn apply_view<'a>(&'a self, d: &'a Loaded) -> Element<'a, Message> {
        let mut col = column![text(crate::i18n::tr("Применить к фото"))
            .size(crate::theme::HEADING)
            .font(crate::theme::STRONG)]
        .spacing(10);
        if d.style.status != "ready" {
            col = col.push(
                text(crate::i18n::tr("Станет доступно после компиляции стиля.")).style(muted),
            );
            return container(col)
                .width(360)
                .padding(14)
                .style(theme::card)
                .into();
        }
        let files = if self.files.is_empty() {
            String::new()
        } else {
            crate::trf!("+ {} новых", "+ {} new", self.files.len())
        };
        col = col.push(
            row![
                button(text(crate::i18n::tr("Загрузить новые фото…")))
                    .style(theme::secondary)
                    .on_press(wrap(Msg::AddFiles)),
                text(files).style(muted)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
        if !d.photos.is_empty() {
            let all = self.chosen.len() == d.photos.len();
            col = col.push(
                checkbox(all)
                    .style(crate::theme::checkbox)
                    .label(crate::i18n::tr("или выбрать из галереи — все"))
                    .on_toggle(|v| wrap(Msg::SelectAll(v))),
            );
            let mut list = column![].spacing(4);
            for p in &d.photos {
                let id = p.id.clone();
                list = list.push(
                    checkbox(self.chosen.contains(&p.id))
                        .style(crate::theme::checkbox)
                        .label(p.name.as_str())
                        .on_toggle(move |v| wrap(Msg::Toggle(id.clone(), v))),
                );
            }
            col = col.push(scrollable(list).height(Length::Fill));
        }
        col = col.push(
            checkbox(self.from_original)
                .style(crate::theme::checkbox)
                .label(crate::i18n::tr(
                    "применять к оригиналу (v0), а не к текущей версии",
                ))
                .on_toggle(|v| wrap(Msg::FromOriginal(v))),
        );
        let can = (!self.chosen.is_empty() || !self.files.is_empty()) && !self.working;
        col = col.push(
            button(text(if self.chosen.len() + self.files.len() > 3 {
                crate::i18n::choose("Пробная серия", "Test batch first")
            } else {
                crate::i18n::tr("Запустить пакет")
            }))
            .style(theme::primary)
            .on_press_maybe(can.then_some(wrap(Msg::Run))),
        );
        container(col)
            .width(360)
            .height(Length::Fill)
            .padding(14)
            .style(theme::card)
            .into()
    }
}

fn kind_radio(label: &str, k: Kind, current: Option<Kind>, enabled: bool) -> Element<'_, Message> {
    let r = radio(label, k, current, |k| wrap(Msg::Kind(k))).style(theme::radio);
    if enabled {
        r.into()
    } else {
        container(r)
            .style(|t: &iced::Theme| container::Style {
                text_color: Some(theme::muted(t)),
                ..Default::default()
            })
            .into()
    }
}

/// Mode availability as in `templates/style.html` (requirement R10.4).
pub fn kind_allowed(k: Kind, d: &Loaded) -> bool {
    match k {
        Kind::Script => d.script.is_some(),
        Kind::Lut => d.has_lut,
        Kind::Generative => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx, SID};

    async fn loaded(ctx: &Ctx) -> Loaded {
        let (app, cache) = (ctx.app.clone(), ctx.cache.clone());
        let _ = (app, cache);
        // `load` is a task; build the same data directly.
        let style = ctx.app.root.load_style(SID).unwrap();
        let dir = ctx.app.root.style_dir(SID).unwrap();
        Loaded {
            script: ctx
                .app
                .styles
                .recipe(SID)
                .ok()
                .and_then(|_| std::fs::read_to_string(dir.join("style.json")).ok()),
            has_lut: dir.join("style.cube").is_file(),
            log: vec![],
            images: vec![],
            photos: ctx.app.root.list_photos().unwrap(),
            style,
        }
    }

    #[tokio::test]
    async fn script_and_lut_need_their_files() {
        let (_t, ctx) = fake_ctx();
        let d = loaded(&ctx).await;
        assert!(!kind_allowed(Kind::Script, &d));
        assert!(!kind_allowed(Kind::Lut, &d));
        assert!(kind_allowed(Kind::Generative, &d));
        let dir = ctx.app.root.style_dir(SID).unwrap();
        std::fs::write(
            dir.join("style.json"),
            r#"{"version":2,"kind":"script","ops":[{"op":"bw"}]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("style.cube"), "LUT_3D_SIZE 2").unwrap();
        let d = loaded(&ctx).await;
        assert!(kind_allowed(Kind::Script, &d) && kind_allowed(Kind::Lut, &d));
    }

    #[test]
    fn settings_are_saved_like_the_web_form() {
        let (_t, ctx) = fake_ctx();
        let (mut s, _) = StyleScreen::new(&ctx, SID.into());
        let _ = s.update(&ctx, Msg::Strength(0.437));
        assert_eq!(s.settings.harmonize_strength, 0.45);
        let saved = ekphrasis::service::set_style_settings(
            &ctx.app,
            SID,
            Settings {
                harmonize: true,
                harmonize_strength: 0.437,
                qa: false,
                qa_threshold: 8,
                qa_attempts: 3,
            },
        )
        .unwrap();
        let back = Settings::from_style(&saved);
        assert_eq!(
            (
                back.harmonize_strength,
                back.qa,
                back.qa_threshold,
                back.qa_attempts
            ),
            (0.44, false, 8, 3)
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn editor_opens_with_steps_and_renames_without_recompile() {
        let (_t, ctx) = fake_ctx();
        let (mut s, _) = StyleScreen::new(&ctx, SID.into());
        s.data = Some(loaded(&ctx).await);
        let _ = s.update(&ctx, Msg::Edit(true));
        let style = ctx.app.root.load_style(SID).unwrap();
        let (name, steps) = s.editing.as_ref().expect("editor open");
        assert_eq!(name, &style.name);
        assert_eq!(steps.text().trim_end(), style.steps.join("\n"));
        let _ = s.update(&ctx, Msg::EditName("Renamed".into()));
        let text = s.editing.as_ref().unwrap().1.text();
        let restarted = ekphrasis::service::edit_style(&ctx.app, SID, "Renamed", &text).unwrap();
        assert!(!restarted);
        let _ = s.update(&ctx, Msg::Edited(Ok(false)));
        assert!(s.editing.is_none());
        let copy = ctx.app.styles.duplicate(SID, "").unwrap();
        assert_eq!(copy.name, "Renamed (копия)");
        assert_eq!(ctx.app.root.load_style(SID).unwrap().name, "Renamed");
    }
}
