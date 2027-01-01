//! Install local or downloaded packs without changing the draft.
mod download;

use super::{Arc, Ctx, Handle, Sticker, Task};
use iced::widget::{button, column, image, pick_list, row, space, text};
use iced::{Alignment, Element, Length};

use super::{blocking, pack, t, wrap, Editor, Layer, Message, Msg, Pack, Res, MAX_STICKERS};
use crate::theme;

pub(super) enum Install {
    Loading,
    Ready,
    Importing(Arc<()>),
    Downloading(Arc<()>),
    Retry,
}

impl Install {
    fn available(&self) -> bool {
        matches!(self, Self::Ready | Self::Retry)
    }

    // A previous editor may finish a download after the user opens a new clip.
    pub(super) fn finish(&mut self, key: &Arc<()>, failed: bool) -> bool {
        match self {
            Self::Importing(job) | Self::Downloading(job) if Arc::ptr_eq(key, job) => {
                *self = if failed && matches!(self, Self::Downloading(_)) {
                    Self::Retry
                } else {
                    Self::Ready
                };
                true
            }
            _ => false,
        }
    }
}

async fn import(root: lumo_core::store::Root) -> Res<Option<Pack>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title(t("Импорт набора", "Import overlay pack"))
        .add_filter("Lumo", &["lumopack", "ekpack", "zip"])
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
    fn hud_pack_installed(&self) -> bool {
        self.packs.iter().any(|p| p.id == download::SHA256)
    }

    pub(super) fn install_pack(&mut self, ctx: &Ctx, download: bool) -> Task<Message> {
        if !self.install.available() || (download && self.hud_pack_installed()) {
            return Task::none();
        }
        let root = ctx.app.root.clone();
        let key = Arc::new(());
        self.install = if download {
            Install::Downloading(key.clone())
        } else {
            Install::Importing(key.clone())
        };
        Task::perform(
            async move {
                if download {
                    download::download(root).await.map(Some)
                } else {
                    import(root).await
                }
            },
            move |result| wrap(Msg::Imported(key, result)),
        )
    }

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
            button(text(if matches!(self.install, Install::Importing(_)) {
                t("Загрузка…", "Importing…")
            } else {
                t("Импорт…", "Import…")
            }))
            .style(theme::secondary)
            .on_press_maybe(self.install.available().then_some(wrap(Msg::Import)))
        ]
        .align_y(Alignment::Center)]
        .spacing(6);
        if self.hud_pack_installed() {
            panel = panel.push(text("Anna HUD pack installed").size(theme::SMALL));
        } else {
            let label = match self.install {
                Install::Downloading(_) => "Downloading HUD pack…",
                Install::Retry => "Retry HUD pack download",
                _ => "Download HUD pack",
            };
            panel = panel.push(
                button(text(label))
                    .style(theme::secondary)
                    .on_press_maybe(self.install.available().then_some(wrap(Msg::Download))),
            );
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx, test_pack};

    #[tokio::test]
    async fn picker_retries_and_ignores_duplicate_and_stale_requests() {
        let (_temp, mut ctx) = fake_ctx();
        ctx.app.root.offline = true;
        let mut editor = Editor {
            shown: Some(0),
            ..Editor::default()
        };
        let update = |editor: &mut Editor, msg| editor.update(&ctx, msg, "video", 0, true);
        assert_eq!(update(&mut editor, Msg::Download).units(), 0);
        let _ = update(&mut editor, Msg::Packs("video".into(), 0, Ok(vec![])));
        assert_eq!(update(&mut editor, Msg::Download).units(), 1);
        let Install::Downloading(first) = &editor.install else {
            panic!("expected an active download");
        };
        let first = first.clone();
        assert_eq!(update(&mut editor, Msg::Download).units(), 0);
        let _ = update(
            &mut editor,
            Msg::Imported(first.clone(), Err("offline".into())),
        );
        assert!(matches!(editor.install, Install::Retry));

        assert_eq!(update(&mut editor, Msg::Download).units(), 1);
        let _ = update(&mut editor, Msg::Imported(first, Err("stale".into())));
        let Install::Downloading(second) = &editor.install else {
            panic!("stale result cancelled the retry");
        };
        let second = second.clone();
        let mut pack = pack::import_bytes(&ctx.app.root, &test_pack(), None).unwrap();
        // Simulate the catalog ID of the published pack without shipping its artwork.
        pack.id = download::SHA256.into();
        let _ = update(&mut editor, Msg::Imported(second, Ok(Some(pack))));
        assert!(editor.hud_pack_installed());
        assert_eq!(update(&mut editor, Msg::Download).units(), 0);
        assert!(editor.draft.stickers.is_empty());
    }
}
