//! Native pack picker. Opening a file installs it without changing the draft.
use super::{Arc, Ctx, Handle, Sticker, Task};
use iced::widget::{button, column, image, pick_list, row, space, text};
use iced::{Alignment, Element, Length};

use super::{blocking, pack, t, wrap, Editor, Layer, Message, Msg, Pack, Res, MAX_STICKERS};
use crate::theme;

pub(super) async fn import(root: ek_core::store::Root) -> Res<Option<Pack>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title(t("Импорт набора", "Import overlay pack"))
        .add_filter("Ekphrasis", &["ekpack", "zip"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    blocking(move || pack::import(&root, &path).map(Some)).await
}

#[derive(Clone, PartialEq)]
struct Choice(usize, String);
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

fn picker(
    names: impl Iterator<Item = String>,
    index: usize,
    msg: fn(usize) -> Msg,
) -> Element<'static, Message> {
    let options: Vec<_> = names.enumerate().map(|(i, name)| Choice(i, name)).collect();
    let selected = options.get(index).cloned();
    pick_list(options, selected, move |choice| wrap(msg(choice.0)))
        .width(Length::Fill)
        .into()
}

impl Editor {
    pub(super) fn selection(&self) -> Option<Sticker> {
        let pack = self.packs.get(self.pack)?;
        Some(Sticker::new(pack, pack.assets.get(self.asset)?))
    }

    pub(super) fn preview(&mut self, ctx: &Ctx) -> Task<Message> {
        self.thumbnail = None;
        if self.loading.is_some() {
            return Task::none();
        }
        let Some(sticker) = self.selection() else {
            return Task::none();
        };
        let root = ctx.app.root.clone();
        let key = Arc::new(sticker);
        self.loading = Some(key.clone());
        let job = key.clone();
        Task::perform(
            blocking(move || {
                let rgba = job.thumbnail(&root)?;
                Ok(Handle::from_rgba(
                    rgba.width(),
                    rgba.height(),
                    rgba.into_raw(),
                ))
            }),
            move |result| wrap(Msg::Thumbnail(key, result)),
        )
    }

    pub(super) fn sync_picker(&mut self) {
        if let Layer::Sticker(i) = self.focus {
            let sticker = &self.draft.stickers[i];
            if let Some(p) = self.packs.iter().position(|p| p.id == sticker.pack) {
                self.pack = p;
                self.asset = self.packs[p]
                    .assets
                    .iter()
                    .position(|a| a == &sticker.asset)
                    .unwrap_or(0);
            }
        }
    }

    pub(super) fn pack_picker(&self) -> Element<'_, Message> {
        let mut panel = column![row![
            text(t("Наборы PNG", "PNG packs")).font(theme::STRONG),
            space::horizontal(),
            button(text(if self.importing {
                t("Загрузка…", "Importing…")
            } else {
                t("Импорт…", "Import…")
            }))
            .style(theme::secondary)
            .on_press_maybe((!self.importing).then_some(wrap(Msg::Import)))
        ]
        .align_y(Alignment::Center)]
        .spacing(6);
        if let Some(pack) = self.packs.get(self.pack) {
            panel = panel
                .push(picker(
                    self.packs
                        .iter()
                        .map(|p| format!("{} · {}", p.name, &p.id[..8])),
                    self.pack,
                    Msg::PickPack,
                ))
                .push(picker(
                    pack.assets.iter().map(|a| a.name.clone()),
                    self.asset,
                    Msg::PickAsset,
                ));
            if let Some(handle) = &self.thumbnail {
                panel = panel.push(
                    image(handle.clone())
                        .width(Length::Fill)
                        .height(74)
                        .content_fit(iced::ContentFit::Contain),
                );
            }
            let mut buttons = row![button(text(t("+ Слой", "+ Layer")))
                .style(theme::secondary)
                .on_press_maybe(
                    (self.draft.stickers.len() < MAX_STICKERS).then_some(wrap(Msg::Place(false)))
                )]
            .spacing(6);
            if matches!(self.focus, Layer::Sticker(_)) {
                buttons = buttons.push(
                    button(text(t("Заменить", "Replace")))
                        .style(theme::secondary)
                        .on_press(wrap(Msg::Place(true))),
                );
            }
            panel = panel.push(buttons);
        }
        for (i, s) in self.draft.stickers.iter().enumerate() {
            let k = Layer::Sticker(i);
            panel = panel.push(
                row![
                    button(text(format!("{} · {}", i + 1, s.asset.name)))
                        .width(Length::Fill)
                        .style(theme::chosen_chip(self.focus == k))
                        .on_press(wrap(Msg::Focus(k))),
                    button(text("×")).style(theme::flat).on_press_maybe(
                        (self.draft.layers().count() > 1).then_some(wrap(Msg::Hide(k)))
                    )
                ]
                .spacing(6),
            );
        }
        panel.into()
    }
}
