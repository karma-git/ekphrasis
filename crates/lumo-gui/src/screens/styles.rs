//! Styles list and "new style from text" (requirements R10.1, R10.2, design §6.7).

use iced::widget::{
    button, column, container, row, scrollable, space, text, text_editor, text_input, Row,
};
use iced::{Alignment, Element, Length, Task};
use lumo_core::meta::StyleMeta;

use crate::app::{Message, Route};
use crate::ctx::{blocking, Ctx, Res};
use crate::presets::Presets;
use crate::screens::gallery::{kind_label, muted};
use crate::theme;

type Library = (Vec<StyleMeta>, Vec<(String, String)>);

#[derive(Debug, Clone)]
pub enum Msg {
    ImportLut,
    Imported(Res<Option<String>>),
    Loaded(Res<Library>),
    Name(String),
    Steps(text_editor::Action),
    Preset(String, String),
    Create,
    Created(Res<String>),
}

fn wrap(m: Msg) -> Message {
    Message::Styles(m)
}

pub struct StylesScreen {
    pub styles: Vec<StyleMeta>,
    batches: Vec<(String, String)>,
    name: String,
    steps: text_editor::Content,
    presets: Presets,
    creating: bool,
}

pub fn status_label(s: &StyleMeta) -> &'static str {
    match s.status.as_str() {
        "compiling" => crate::i18n::tr("⏳ компилируется"),
        "ready" => crate::i18n::tr("готов"),
        "error" => crate::i18n::tr("✖ ошибка"),
        _ => crate::i18n::tr("новый"),
    }
}

impl StylesScreen {
    pub fn new(ctx: &Ctx) -> (Self, Task<Message>) {
        let s = Self {
            styles: vec![],
            batches: vec![],
            name: String::new(),
            steps: text_editor::Content::new(),
            presets: Presets::load(&ctx.app.root),
            creating: false,
        };
        (s, Self::load(ctx))
    }

    pub fn load(ctx: &Ctx) -> Task<Message> {
        let app = ctx.app.clone();
        Task::perform(
            blocking(move || {
                let batches = app
                    .batches
                    .list()
                    .into_iter()
                    .map(|b| {
                        let count = b.items.iter().filter(|i| i.status == "done").count();
                        let title = format!(
                            "{} · {count}/{} · {} · {}",
                            b.style_name,
                            b.items.len(),
                            super::batch::label(&b),
                            b.id
                        );
                        (b.id, title)
                    })
                    .collect();
                Ok((app.root.list_styles()?, batches))
            }),
            |r| wrap(Msg::Loaded(r)),
        )
    }

    pub fn update(&mut self, ctx: &Ctx, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Loaded(Ok((styles, batches))) => {
                self.styles = styles;
                self.batches = batches;
                Task::none()
            }
            Msg::Loaded(Err(e)) => Task::done(Message::error(e)),
            Msg::Name(n) => {
                self.name = n;
                Task::none()
            }
            Msg::Steps(a) => {
                self.steps.perform(a);
                Task::none()
            }
            Msg::Preset(name, body) => {
                self.name = name;
                self.steps = text_editor::Content::with_text(&body);
                Task::none()
            }
            Msg::ImportLut => {
                let app = ctx.app.clone();
                Task::perform(
                    async move {
                        let Some(file) = rfd::AsyncFileDialog::new()
                            .add_filter("3D LUT", &["cube"])
                            .pick_file()
                            .await
                        else {
                            return Ok(None);
                        };
                        let path = file.path().to_owned();
                        blocking(move || app.styles.import_lut(&path, None).map(|s| Some(s.id)))
                            .await
                    },
                    |r| wrap(Msg::Imported(r)),
                )
            }
            Msg::Imported(Ok(Some(id))) => Task::done(Message::Nav(Route::Style(id))),
            Msg::Imported(Ok(None)) => Task::none(),
            Msg::Imported(Err(e)) => Task::done(Message::error(e)),
            Msg::Create => {
                if !ctx.capabilities().supports_recipes {
                    return Task::done(Message::error(
                        ctx.unavailable(lumo_codex::runner::Role::Vision).into(),
                    ));
                }
                self.creating = true;
                let (app, name, steps) = (ctx.app.clone(), self.name.clone(), self.steps.text());
                Task::perform(
                    blocking(move || {
                        let style = app.styles.create_text(&name, &steps)?;
                        lumo::service::start_compile(&app, &style.id)?;
                        Ok(style.id)
                    }),
                    |r| wrap(Msg::Created(r)),
                )
            }
            Msg::Created(r) => {
                self.creating = false;
                match r {
                    Ok(sid) => {
                        self.name.clear();
                        self.steps = text_editor::Content::new();
                        Task::done(Message::Nav(Route::Style(sid)))
                    }
                    Err(e) => Task::done(Message::error(e)),
                }
            }
        }
    }

    pub fn view<'a>(&'a self, ctx: &'a Ctx) -> Element<'a, Message> {
        let mut list = column![].spacing(8);
        if self.styles.is_empty() {
            list = list.push(text(crate::i18n::tr("Стилей пока нет.")).style(muted));
        }
        for s in &self.styles {
            list = list.push(
                button(
                    container(
                        row![
                            text(s.name.as_str())
                                .size(crate::theme::HEADING)
                                .font(crate::theme::STRONG),
                            space::horizontal(),
                            text(kind_label(s.kind.as_deref())).style(muted),
                            text(status_label(s)).style(muted)
                        ]
                        .spacing(14)
                        .align_y(Alignment::Center),
                    )
                    .padding([10, 14])
                    .style(theme::card),
                )
                .style(theme::flat)
                .padding(0)
                .width(Length::Fill)
                .on_press(Message::Nav(Route::Style(s.id.clone()))),
            );
        }
        if !self.batches.is_empty() {
            list = list.push(
                text(crate::i18n::choose("Пакеты", "Batches"))
                    .size(theme::HEADING)
                    .font(theme::STRONG),
            );
            for (id, title) in &self.batches {
                list = list.push(
                    button(text(title.as_str()))
                        .style(theme::secondary)
                        .width(Length::Fill)
                        .on_press(Message::Nav(Route::Batch(id.clone()))),
                );
            }
        }
        let mut presets = Row::new().spacing(6);
        for (name, body) in self.presets.iter() {
            presets = presets.push(
                button(text(name).size(crate::theme::SMALL))
                    .style(theme::chip)
                    .on_press(wrap(Msg::Preset(name.into(), body.into()))),
            );
        }
        let can = !self.name.trim().is_empty()
            && !self.steps.text().trim().is_empty()
            && !self.creating
            && ctx.capabilities().supports_recipes;
        let form = container(
            column![
                text(crate::i18n::tr("Новый стиль из описания"))
                    .size(crate::theme::HEADING)
                    .font(crate::theme::STRONG),
                text_input(crate::i18n::tr("Название"), &self.name)
                    .style(crate::theme::input)
                    .on_input(|s| wrap(Msg::Name(s))),
                text_editor(&self.steps)
                    .style(crate::theme::editor)
                    .placeholder(crate::i18n::tr("Шаги, по одному на строку"))
                    .height(160)
                    .on_action(|a| wrap(Msg::Steps(a))),
                scrollable(presets).direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(3).scroller_width(3)
                )),
                crate::screens::photo::tip(
                    button(text(crate::i18n::tr("Создать и скомпилировать")))
                        .style(theme::primary)
                        .on_press_maybe(can.then_some(wrap(Msg::Create))),
                    if ctx.capabilities().supports_recipes {
                        crate::i18n::tr("ИИ скомпилирует описание стиля")
                    } else {
                        ctx.unavailable(lumo_codex::runner::Role::Vision)
                    }
                ),
            ]
            .spacing(10),
        )
        .padding(16)
        .width(420)
        .style(theme::card);
        column![
            row![
                text(crate::i18n::tr("Стили"))
                    .size(crate::theme::TITLE)
                    .font(crate::theme::STRONG),
                space::horizontal(),
                button(text(crate::i18n::choose(
                    "Импорт LUT (.cube)…",
                    "Import LUT (.cube)…"
                )))
                .style(theme::secondary)
                .on_press(wrap(Msg::ImportLut)),
            ]
            .align_y(Alignment::Center),
            row![
                scrollable(list).height(Length::Fill).width(Length::Fill),
                form
            ]
            .spacing(20)
        ]
        .spacing(16)
        .padding([20, 24])
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx, PID};

    // Keep the spawned compiler queued until the first await so the
    // intermediate label cannot race with a fast fake provider.
    #[tokio::test]
    async fn created_styles_compile_to_ready() {
        let (_t, ctx) = fake_ctx();
        let style = ctx
            .app
            .styles
            .create_text("Тёплый", "сделай теплее\nдобавь зерно")
            .unwrap();
        lumo::service::start_compile(&ctx.app, &style.id).unwrap();
        let listed = ctx.app.root.load_style(&style.id).unwrap();
        assert_eq!(status_label(&listed), "⏳ компилируется");
        for _ in 0..500 {
            if ctx.app.root.load_style(&style.id).unwrap().status != "compiling" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(ctx.app.root.load_style(&style.id).unwrap().status, "ready");

        let from_photo = ctx.app.styles.create_photo("Из фото", PID).unwrap();
        assert!(from_photo.ref_before.is_some() && from_photo.ref_after.is_some());
    }
}
