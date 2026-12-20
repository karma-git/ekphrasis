//! A local, editable controller overlay. Render only the small transparent layer
//! when the text changes. A drag updates its position without decoding any photo.

mod stage;

use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use ek_core::meta::PhotoMeta;
use ek_core::store::version;
use ek_imaging::hud::{Action, Button, Hud, MAX_LABEL, MAX_ROWS, MAX_SCALE, MIN_SCALE};
use iced::widget::image::Handle;
use iced::widget::{
    button, canvas, column, container, image, row, scrollable, slider, space, text, text_input, Row,
};
use iced::{Alignment, Element, Length, Task};

use super::{tip, Msg as PhotoMsg, PhotoScreen, Tab, PICTURE_SIDE};
use crate::app::Message;
use crate::cache::Picture;
use crate::ctx::{blocking, Ctx, Res};
use crate::i18n::choose as t;
use crate::screens::gallery::muted;
use crate::theme;

#[derive(Debug, Clone)]
pub enum Msg {
    Loaded(String, u32, Res<Picture>),
    Rendered(Arc<Hud>, Res<Picture>),
    Select(usize),
    Label(usize, String),
    Choose(Button),
    Add,
    Remove(usize),
    Up(usize),
    Scale(u16),
    Opacity(u8),
    Move([f32; 2]),
    Reset,
    Apply,
    Applied(String, u32, Res<PhotoMeta>),
    SavePng,
    Saved(String, u32, Res<Option<PathBuf>>),
}

fn wrap(msg: Msg) -> Message {
    Message::Photo(PhotoMsg::Hud(msg))
}

fn initial() -> Hud {
    Hud::new([
        t("Разбить окно", "Smash window"),
        t("Вскрыть", "Break in"),
        t("Скопировать ключ", "Clone key"),
    ])
}

pub struct Editor {
    shown: Option<u32>,
    base: u32,
    picture: Option<Picture>,
    layer: Option<Picture>,
    rendering: Option<Arc<Hud>>,
    draft: Hud,
    saved: Option<Hud>,
    selected: usize,
    pub saving: bool,
    error: Option<String>,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            shown: None,
            base: 0,
            picture: None,
            layer: None,
            rendering: None,
            draft: initial(),
            saved: None,
            selected: 0,
            saving: false,
            error: None,
        }
    }
}

impl Editor {
    pub fn open(
        &mut self,
        ctx: &Ctx,
        meta: &PhotoMeta,
        shown: u32,
        current: Option<&(u32, Picture)>,
    ) -> Task<Message> {
        if self.shown == Some(shown) && self.error.is_none() {
            return Task::none();
        }
        *self = Self {
            shown: Some(shown),
            base: shown,
            ..Self::default()
        };
        let source = (|| {
            let frame = version(meta, shown)?;
            if let Some(data) = frame.extra.get("ps5_overlay") {
                let draft: Hud = serde_json::from_value(data.clone())?;
                draft.validate()?;
                self.base = frame
                    .parent
                    .ok_or_else(|| ek_core::Error::BadInput("Missing PS5 overlay parent".into()))?;
                self.saved = Some(draft.clone());
                self.draft = draft;
            }
            Ok::<_, ek_core::Error>(version(meta, self.base)?.file.clone())
        })();
        let file = match source {
            Ok(file) => file,
            Err(e) => {
                self.error = Some(e.to_string());
                return Task::none();
            }
        };
        if let Some((_, picture)) = current.filter(|(n, _)| *n == self.base) {
            self.picture = Some(picture.clone());
            return self.render();
        }
        let (root, cache, pid) = (ctx.app.root.clone(), ctx.cache.clone(), meta.id.clone());
        let id = pid.clone();
        Task::perform(
            blocking(move || cache.version_picture(&root, &id, &file, Some(PICTURE_SIDE))),
            move |r| wrap(Msg::Loaded(pid, shown, r)),
        )
    }

    // At most one preview at a time. If edits arrive while rasterizing, render
    // only the latest draft after this task completes.
    fn render(&mut self) -> Task<Message> {
        let Some(source) = self.picture.as_ref() else {
            return Task::none();
        };
        if self.rendering.is_some() {
            return Task::none();
        }
        let size = (source.width, source.height);
        let draft = Arc::new(self.draft.clone());
        self.rendering = Some(draft.clone());
        let key = draft.clone();
        Task::perform(
            blocking(move || {
                let pixels = draft.layer(size)?;
                let (width, height) = pixels.dimensions();
                Ok(Picture {
                    width,
                    height,
                    handle: Handle::from_rgba(width, height, pixels.into_raw()),
                })
            }),
            move |result| wrap(Msg::Rendered(key, result)),
        )
    }

    pub fn export(&self) -> Option<(u32, Hud)> {
        self.layer.as_ref().map(|_| (self.base, self.draft.clone()))
    }

    pub fn stage(&self) -> Element<'_, Message> {
        if let (Some(photo), Some(layer)) = (&self.picture, &self.layer) {
            canvas(stage::Stage {
                photo,
                layer,
                position: self.draft.position,
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        } else if let Some(photo) = self.picture.as_ref().filter(|_| self.error.is_none()) {
            image(photo.handle.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(iced::ContentFit::Contain)
                .into()
        } else {
            let label = self.error.as_deref().unwrap_or(t("Загрузка…", "Loading…"));
            container(text(label).style(muted))
                .center(Length::Fill)
                .into()
        }
    }
}

pub fn update(screen: &mut PhotoScreen, ctx: &Ctx, msg: Msg) -> Task<Message> {
    let busy = screen.busy(ctx);
    let editor = &mut screen.hud;
    let n = screen.shown;
    let draft = &mut editor.draft;
    match msg {
        Msg::Loaded(ref pid, source, _)
        | Msg::Applied(ref pid, source, _)
        | Msg::Saved(ref pid, source, _)
            if pid != &screen.pid || editor.shown != Some(source) =>
        {
            return Task::none()
        }
        Msg::Loaded(_, _, Ok(picture)) => editor.picture = Some(picture),
        Msg::Loaded(_, _, Err(error)) => {
            editor.error = Some(error);
            return Task::none();
        }
        Msg::Rendered(key, result) => {
            if !editor
                .rendering
                .as_ref()
                .is_some_and(|job| Arc::ptr_eq(job, &key))
            {
                return Task::none();
            }
            editor.rendering = None;
            if key.rows != draft.rows || key.scale != draft.scale || key.opacity != draft.opacity {
                return editor.render();
            }
            match result {
                Ok(layer) => {
                    editor.layer = Some(layer);
                    editor.error = None;
                }
                Err(e) => {
                    editor.layer = None;
                    editor.error = Some(e);
                }
            }
            return Task::none();
        }
        Msg::Applied(_, source, result) => {
            editor.saving = false;
            return match result {
                Err(e) => Task::done(Message::error(e)),
                Ok(meta) if source != n => screen.update(ctx, PhotoMsg::Loaded(Ok(meta))),
                Ok(meta) => {
                    let current = meta.current;
                    editor.saved = Some(draft.clone());
                    // The file watcher may already have delivered this metadata.
                    // Always select the new version and refresh the regular viewer.
                    let refresh = screen.update(ctx, PhotoMsg::Loaded(Ok(meta)));
                    screen.hud.shown = Some(current);
                    Task::batch([refresh, screen.show(ctx, current)])
                }
            };
        }
        Msg::Saved(_, _, result) => {
            editor.saving = false;
            return match result {
                Ok(Some(file)) => Task::done(Message::info(crate::trf!(
                    "PNG сохранён в {}",
                    "PNG saved to {}",
                    file.display()
                ))),
                Ok(None) => Task::none(),
                Err(e) => Task::done(Message::error(e)),
            };
        }
        _ if editor.saving || screen.tab != Tab::Hud || editor.shown != Some(n) => {
            return Task::none()
        }
        Msg::Apply => {
            if busy
                || editor.layer.is_none()
                || editor.rendering.is_some()
                || editor.saved.as_ref() == Some(draft)
            {
                return Task::none();
            }
            editor.saving = true;
            let (app, pid, base, spec) = (
                ctx.app.clone(),
                screen.pid.clone(),
                editor.base,
                draft.clone(),
            );
            let id = pid.clone();
            return Task::perform(
                blocking(move || {
                    ek_imaging::tools::apply_hud(&app.root, app.jobs.locks(), &id, base, &spec)
                }),
                move |r| wrap(Msg::Applied(pid, n, r)),
            );
        }
        Msg::SavePng if editor.layer.is_some() => {
            editor.saving = true;
            let pid = screen.pid.clone();
            let spec = draft.clone();
            return Task::perform(save_png(ctx.app.root.clone(), spec), move |r| {
                wrap(Msg::Saved(pid, n, r))
            });
        }
        Msg::Select(i) if i < draft.rows.len() => {
            editor.selected = i;
            return Task::none();
        }
        Msg::Label(i, value) if i < draft.rows.len() => {
            editor.selected = i;
            draft.rows[i].label = value
                .chars()
                .filter(|ch| !ch.is_control())
                .take(MAX_LABEL)
                .collect();
        }
        Msg::Choose(button) => draft.rows[editor.selected].button = button,
        Msg::Add if draft.rows.len() < MAX_ROWS => {
            let button = Button::ALL
                .into_iter()
                .find(|b| !draft.rows.iter().any(|row| row.button == *b))
                .unwrap_or(Button::Cross);
            editor.selected = draft.rows.len();
            draft.rows.push(Action {
                label: String::new(),
                button,
            });
        }
        Msg::Remove(i) if draft.rows.len() > 1 && i < draft.rows.len() => {
            draft.rows.remove(i);
            editor.selected = i.min(draft.rows.len() - 1);
        }
        Msg::Up(i) if i > 0 && i < draft.rows.len() => {
            draft.rows.swap(i, i - 1);
            editor.selected = i - 1;
        }
        Msg::Move(pos) if pos.iter().all(|v| v.is_finite()) => {
            draft.position = pos.map(|v| v.clamp(0., 1.));
            return Task::none();
        }
        Msg::Scale(scale) => draft.scale = scale.clamp(MIN_SCALE, MAX_SCALE),
        Msg::Opacity(value) => draft.opacity = value.clamp(1, 100),
        Msg::Reset => {
            *draft = initial();
            editor.selected = 0;
        }
        _ => return Task::none(),
    }
    editor.render()
}

async fn save_png(root: ek_core::store::Root, draft: Hud) -> Res<Option<PathBuf>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title(t("Кнопки PS5 без фона", "Transparent PS5 layer"))
        .add_filter("PNG", &["png"])
        .set_file_name("PS5.png")
        .save_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();
    blocking(move || {
        let layer = draft.layer((4800, 4800))?;
        let bytes =
            ek_imaging::export::encode(&layer.into(), ek_imaging::export::Format::Png, 100, None)?;
        root.write_export(&path, &bytes, true)?;
        Ok(Some(path))
    })
    .await
}

static ICONS: LazyLock<Vec<(Button, Handle)>> = LazyLock::new(|| {
    Button::ALL
        .into_iter()
        .map(|b| {
            let rgba = b.icon(96);
            (
                b,
                Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw()),
            )
        })
        .collect()
});

fn icon(key: Button) -> iced::widget::Image {
    let (_, handle) = ICONS.iter().find(|(b, _)| *b == key).unwrap();
    image(handle.clone()).width(30).height(24)
}

fn name(key: Button) -> &'static str {
    use Button::*;
    match key {
        Cross => t("Крест", "Cross"),
        Square => t("Квадрат", "Square"),
        Circle => t("Круг", "Circle"),
        Triangle => t("Треугольник", "Triangle"),
        L1 => "L1",
        L2 => "L2",
        L3 => "L3",
        R1 => "R1",
        R2 => "R2",
        R3 => "R3",
        Up => t("Вверх", "Up"),
        Right => t("Вправо", "Right"),
        Left => t("Влево", "Left"),
        Down => t("Вниз", "Down"),
        LeftStick => t("Левый стик", "Left stick"),
        RightStick => t("Правый стик", "Right stick"),
        Touchpad => t("Сенсорная панель", "Touch pad"),
        Options => "Options",
        Create => "Create",
        Ps => "PS",
        Mute => t("Микрофон", "Mute"),
    }
}

impl Editor {
    pub fn pane(&self, next: u32, busy: bool) -> Element<'_, Message> {
        let rows = &self.draft.rows;
        let mut items = column![].spacing(6);
        for (i, item) in rows.iter().enumerate() {
            let select = button(icon(item.button))
                .style(theme::chosen_chip(self.selected == i))
                .padding([3, 7])
                .on_press(wrap(Msg::Select(i)));
            items = items.push(
                row![
                    text_input(t("Только кнопка", "Button only"), &item.label)
                        .style(theme::input)
                        .on_input(move |s| wrap(Msg::Label(i, s)))
                        .width(Length::Fill),
                    tip(
                        select,
                        t(
                            "Выбрать кнопку для этой строки",
                            "Choose a button for this row"
                        )
                    ),
                    tip(
                        button(text("↑"))
                            .style(theme::flat)
                            .padding([5, 6])
                            .on_press_maybe((i > 0).then_some(wrap(Msg::Up(i)))),
                        t("Выше", "Move up")
                    ),
                    tip(
                        button(text("×"))
                            .style(theme::flat)
                            .padding([5, 6])
                            .on_press_maybe((rows.len() > 1).then_some(wrap(Msg::Remove(i)))),
                        t("Удалить строку", "Remove row")
                    ),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        }
        let current = rows[self.selected].button;
        let mut palette = column![].spacing(5);
        for group in Button::ALL.chunks(7) {
            let mut line = Row::new().spacing(5);
            for &key in group {
                line = line.push(tip(
                    button(icon(key))
                        .padding([4, 7])
                        .style(theme::chosen_chip(key == current))
                        .on_press(wrap(Msg::Choose(key))),
                    name(key),
                ));
            }
            palette = palette.push(line);
        }
        let mut anchors = row![].spacing(5);
        for (glyph, pos) in [
            ("↖", [0.05, 0.05]),
            ("↗", [0.95, 0.05]),
            ("◎", [0.5, 0.5]),
            ("↙", [0.05, 0.95]),
            ("↘", [0.95, 0.95]),
        ] {
            anchors = anchors.push(
                button(text(glyph).size(16))
                    .style(theme::chosen_chip(self.draft.position == pos))
                    .padding([2, 10])
                    .on_press(wrap(Msg::Move(pos))),
            );
        }
        let active = self.selected + 1;
        let controls = column![
            row![
                text(t("Подсказки PS5", "PS5 prompts"))
                    .size(theme::HEADING)
                    .font(theme::STRONG),
                space::horizontal(),
                button(text(t("Сбросить", "Reset")))
                    .style(theme::flat)
                    .on_press(wrap(Msg::Reset)),
            ]
            .align_y(Alignment::Center),
            items,
            row![
                button(text(t("+ Строка", "+ Row")))
                    .style(theme::secondary)
                    .on_press_maybe((rows.len() < MAX_ROWS).then_some(wrap(Msg::Add))),
                text(t(
                    "Без текста останется значок",
                    "Leave blank for the icon alone"
                ))
                .size(theme::SMALL)
                .style(muted),
            ]
            .align_y(Alignment::Center)
            .spacing(10),
            text(crate::trf!(
                "Кнопка для строки {active}  ·  {}",
                "Button for row {active}  ·  {}",
                name(current)
            ))
            .font(theme::STRONG),
            palette,
            text(t(
                "Нажмите на значок в строке, затем выберите замену.",
                "Select a row’s icon, then choose its replacement."
            ))
            .size(theme::SMALL)
            .style(muted),
            row![
                text(t("Размер", "Size")).width(100),
                slider(MIN_SCALE..=MAX_SCALE, self.draft.scale, |v| wrap(
                    Msg::Scale(v)
                ))
                .step(5u16),
                text(format!("{}%", self.draft.scale)).width(42)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text(t("Видимость", "Opacity")).width(100),
                slider(1..=100, self.draft.opacity, |v| wrap(Msg::Opacity(v))),
                text(format!("{}%", self.draft.opacity)).width(42)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![text(t("Положение", "Position")).width(100), anchors]
                .spacing(8)
                .align_y(Alignment::Center),
            text(t(
                "Перетащите блок мышью или нажмите на нужное место на фото.",
                "Drag the prompts or click anywhere on the photo to place them."
            ))
            .size(theme::SMALL)
            .style(muted),
        ]
        .spacing(12)
        .padding([0, 7]);
        let ready = self.layer.is_some() && self.rendering.is_none() && !self.saving;
        let changed = self.saved.as_ref() != Some(&self.draft);
        let label = if changed {
            crate::trf!("Применить → v{next}", "Apply → v{next}")
        } else {
            t("Сохранено", "Saved").to_owned()
        };
        column![
            scrollable(controls).height(Length::Fill),
            text(t(
                "Локально · Оригинал сохранится",
                "On device · Keeps the original"
            ))
            .style(muted)
            .size(theme::SMALL),
            row![
                button(text(t("PNG без фона…", "Transparent PNG…")))
                    .style(theme::secondary)
                    .on_press_maybe(ready.then_some(wrap(Msg::SavePng))),
                space::horizontal(),
                super::busy_tip(
                    button(text(label))
                        .style(theme::primary)
                        .on_press_maybe((ready && changed && !busy).then_some(wrap(Msg::Apply))),
                    busy
                )
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .into()
    }
}
