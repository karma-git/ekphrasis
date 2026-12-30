//! PS5 layer picker and the controls for the selected sticker.

use iced::widget::image::Handle;
use iced::widget::{
    button, canvas, checkbox, column, container, image, row, scrollable, slider, space, text,
    text_input, Row,
};
use iced::{Alignment, Element, Length};
use lumo_imaging::hud::{
    alarm_icon, Button, Character, Layer, Layout, MAX_ROWS, MAX_SCALE, MIN_SCALE,
};
use std::sync::LazyLock;

use super::{stage::SwitchPreview, wrap, Editor, Msg};
use crate::app::Message;
use crate::i18n::choose as t;
use crate::screens::gallery::muted;
use crate::screens::photo::{busy_tip, tip};
use crate::theme;

static ALARM: LazyLock<Handle> = LazyLock::new(|| {
    let rgba = alarm_icon(96);
    Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
});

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
    fn layer_picker(&self) -> Element<'_, Message> {
        let mut picker = Row::new().align_y(Alignment::Center).spacing(5);
        for (kind, label) in [
            (Layer::Menu, t("Подсказки", "Prompts")),
            (Layer::Switch, t("Джейсон и Люсия", "Jason & Lucia")),
        ] {
            let visible = self.draft.layout.visible(kind);
            let mut item = Row::new().spacing(5).align_y(Alignment::Center);
            if !visible {
                item = item.push(text("+").font(theme::STRONG));
            }
            if kind == Layer::Switch {
                item = item.push(icon(Button::R1).width(23).height(18));
            }
            let chip = button(item.push(text(label)))
                .style(theme::chosen_chip(kind == self.focus))
                .padding([5, 8])
                .on_press(wrap(Msg::Focus(kind)));
            picker = picker.push(chip);
            if visible && self.draft.layers().count() > 1 {
                picker = picker.push(tip(
                    button(text("×"))
                        .style(theme::flat)
                        .padding([4, 5])
                        .on_press(wrap(Msg::Hide(kind))),
                    if kind == Layer::Menu {
                        t("Скрыть подсказки", "Hide prompts")
                    } else {
                        t("Скрыть переключатель", "Hide character switch")
                    },
                ));
            }
        }
        picker.into()
    }

    fn characters(&self) -> Element<'_, Message> {
        let active = self.draft.switcher.active;
        let mut choices = Row::new().spacing(8);
        for (person, name) in [
            (Character::Jason, t("Джейсон", "Jason")),
            (Character::Lucia, t("Люсия", "Lucia")),
        ] {
            choices = choices.push(
                button(text(name).center().width(Length::Fill))
                    .style(theme::chosen_chip(active == person))
                    .padding(8)
                    .width(Length::Fill)
                    .on_press(wrap(Msg::Character(person))),
            );
        }
        let preview: Element<'_, Message> =
            match self.layers.iter().find(|(kind, _)| *kind == Layer::Switch) {
                Some((_, picture)) => canvas(SwitchPreview {
                    picture,
                    switcher: &self.draft.switcher,
                })
                .width(302)
                .height(120)
                .into(),
                None => text(t("Загрузка портретов…", "Loading portraits…"))
                    .style(muted)
                    .into(),
            };
        column![
            text(t("Выбранный герой", "Active character")).font(theme::STRONG),
            container(preview).center_x(Length::Fill).center_y(132),
            choices,
            text(t(
                "Нажмите на портрет, чтобы выбрать героя, или на R1, чтобы переключиться.",
                "Select a portrait or click R1 to switch characters."
            ))
            .size(theme::SMALL)
            .style(muted)
        ]
        .spacing(10)
        .into()
    }

    fn menu(&self) -> Element<'_, Message> {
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
                        button(
                            image(ALARM.clone())
                                .width(21)
                                .height(21)
                                .opacity(if item.alarm { 1.0_f32 } else { 0.42_f32 })
                        )
                        .padding([4, 5])
                        .style(theme::chosen_chip(item.alarm))
                        .on_press(wrap(Msg::Alarm(i))),
                        if item.alarm {
                            t("Убрать сигнализацию", "Remove alarm")
                        } else {
                            t("Добавить сигнализацию", "Add alarm")
                        }
                    ),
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
        let active = self.selected + 1;
        column![
            row![
                checkbox(self.draft.buttons_left)
                    .style(theme::checkbox)
                    .label(t("Кнопки слева", "Buttons on left"))
                    .on_toggle(|v| wrap(Msg::ButtonsLeft(v))),
                space::horizontal(),
                text(t("Авто", "Car")).style(muted),
                tip(
                    button(text("RU"))
                        .padding([4, 8])
                        .style(theme::secondary)
                        .on_press(wrap(Msg::CarMenu { russian: true })),
                    t(
                        "Заменить строки на «Отмычка» и «Разбить окно»",
                        "Replace prompts with Russian car actions"
                    )
                ),
                tip(
                    button(text("EN"))
                        .padding([4, 8])
                        .style(theme::secondary)
                        .on_press(wrap(Msg::CarMenu { russian: false })),
                    t(
                        "Заменить строки на Slim Jim и Smash Window",
                        "Replace prompts with Slim Jim and Smash Window"
                    )
                ),
            ]
            .spacing(7)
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
                "Щит включает сигнализацию. Для замены кнопки нажмите на её значок в строке.",
                "Toggle the shield for an alarm. Select a row’s button to replace it."
            ))
            .size(theme::SMALL)
            .style(muted),
        ]
        .spacing(9)
        .into()
    }

    pub fn pane(&self, next: Option<u32>, busy: bool) -> Element<'_, Message> {
        let (scale, opacity) = match self.focus {
            Layer::Sticker(i) => {
                let item = &self.draft.stickers[i];
                (item.scale, item.opacity)
            }
            Layer::Menu => (self.draft.scale, self.draft.opacity),
            Layer::Switch => (self.draft.switcher.scale, self.draft.switcher.opacity),
        };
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
                    .style(theme::chosen_chip(self.draft.position(self.focus) == pos))
                    .padding([2, 10])
                    .on_press(wrap(Msg::Move(pos))),
            );
        }
        let controls = column![
            row![
                text(t("Слои PS5", "PS5 layers"))
                    .size(theme::HEADING)
                    .font(theme::STRONG),
                space::horizontal(),
                button(text(t("Сбросить", "Reset")))
                    .style(theme::flat)
                    .on_press(wrap(Msg::Reset)),
            ]
            .align_y(Alignment::Center),
            self.layer_picker(),
            self.pack_picker(),
            match self.focus {
                Layer::Sticker(_) => text(t(
                    "Готовый PNG · текст внутри изображения",
                    "PNG layer · text is part of the image"
                ))
                .style(muted)
                .size(theme::SMALL)
                .into(),
                Layer::Menu => self.menu(),
                Layer::Switch => self.characters(),
            },
            row![
                text(t("Размер", "Size")).width(100),
                slider(MIN_SCALE..=MAX_SCALE, scale, |v| wrap(Msg::Scale(v))).step(5u16),
                text(format!("{}%", scale)).width(42)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text(t("Видимость", "Opacity")).width(100),
                slider(1..=100, opacity, |v| wrap(Msg::Opacity(v))),
                text(format!("{}%", opacity)).width(42)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![text(t("Положение", "Position")).width(100), anchors]
                .spacing(8)
                .align_y(Alignment::Center),
            text(t(
                "Перетащите блок мышью или нажмите на нужное место в кадре.",
                "Drag the prompts or click anywhere in the frame to place them."
            ))
            .size(theme::SMALL)
            .style(muted),
        ]
        .spacing(10)
        .padding([0, 7]);
        let ready = !self.layers.is_empty() && self.rendering.is_none() && !self.saving;
        let changed = self.saved.as_ref() != Some(&self.draft);
        let (label, action) = if let Some(next) = next {
            let label = if changed {
                crate::trf!("Применить → v{next}", "Apply → v{next}")
            } else {
                t("Сохранено", "Saved").to_owned()
            };
            (
                label,
                (ready && changed && !busy).then_some(wrap(Msg::Apply)),
            )
        } else {
            let label = if self.saving {
                t("Экспорт…", "Exporting…")
            } else {
                t("Экспорт MP4…", "Export MP4…")
            };
            (
                label.to_owned(),
                (ready && !busy).then_some(Message::Video(super::video::Msg::Export)),
            )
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
                button(text(match (self.draft.layout, self.focus) {
                    (_, Layer::Sticker(_)) => t("PNG слоя…", "Layer PNG…"),
                    (Layout::Both, Layer::Menu) => t("PNG подсказок…", "Prompts PNG…"),
                    (Layout::Both, Layer::Switch) => t("PNG героев…", "Characters PNG…"),
                    _ => t("PNG без фона…", "Transparent PNG…"),
                }))
                .style(theme::secondary)
                .on_press_maybe(ready.then_some(wrap(Msg::SavePng))),
                space::horizontal(),
                busy_tip(
                    button(text(label))
                        .style(theme::primary)
                        .on_press_maybe(action),
                    busy
                )
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .into()
    }
}
