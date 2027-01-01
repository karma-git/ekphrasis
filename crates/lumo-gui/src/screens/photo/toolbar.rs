//! Photo identity and actions stay outside the scrolling tool panes.
use iced::widget::{
    button, column, container, mouse_area, opaque, operation, row, space, stack, text,
};
use iced::{Alignment, Element, Length, Task};
use lumo_core::meta::{PhotoMeta, Version};

use super::{busy_tip, export, muted, tip, Ctx, Msg, PhotoScreen, Tab};
use crate::app::Message;
use crate::i18n::{choose, tr};
use crate::theme;
use export::focus;

const FILE: &str = "photo-file";
const CANCEL: &str = "photo-cancel";
const DELETE: &str = "photo-delete";

#[derive(PartialEq, Eq)]
pub(super) enum FileMenu {
    Closed,
    Open,
    Confirm,
}

pub(super) fn version_label(viewed: &Version) -> String {
    let n = viewed.n;
    match viewed.parent {
        Some(parent) => crate::trf!("v{n} от v{parent}", "v{n} from v{parent}"),
        None => crate::trf!("v{n} · Оригинал", "v{n} · Original"),
    }
}

impl PhotoScreen {
    pub(super) fn set_menu(&mut self, menu: FileMenu) -> Task<Message> {
        self.file_menu = menu;
        operation::focus(if self.file_menu == FileMenu::Closed {
            FILE
        } else {
            CANCEL
        })
    }

    pub(super) fn move_focus(&self, reverse: bool, ctx: &Ctx) -> Task<Message> {
        match self.file_menu {
            FileMenu::Closed if reverse => operation::focus_previous(),
            FileMenu::Closed => operation::focus_next(),
            _ if self.busy(ctx) => operation::focus(CANCEL),
            _ => operation::is_focused(CANCEL)
                .then(|cancel| operation::focus(if cancel { DELETE } else { CANCEL })),
        }
    }

    pub(super) fn with_toolbar<'a>(
        &'a self,
        body: Element<'a, Message>,
        meta: &'a PhotoMeta,
        viewed: &Version,
        busy: bool,
    ) -> Element<'a, Message> {
        let n = viewed.n;
        let current = meta.current;
        // Keep both ends of a long name, including the extension. The File
        // menu and tooltip always expose the original, even at minimum width.
        let length = meta.name.chars().count();
        let short = if length > 40 {
            let prefix: String = meta.name.chars().take(27).collect();
            let suffix: String = meta.name.chars().skip(length - 12).collect();
            format!("{prefix}…{suffix}")
        } else {
            meta.name.clone()
        };
        let name = tip(
            container(
                text(short)
                    .size(theme::HEADING)
                    .font(theme::STRONG)
                    .wrapping(text::Wrapping::Glyph),
            )
            .width(Length::Fill)
            .height(20)
            .clip(true),
            &meta.name,
        );
        let mut actions = row![].spacing(8).align_y(Alignment::Center);
        if self.tab == Tab::Codex {
            if n != 0 {
                actions = actions.push(
                    mouse_area(
                        container(text(tr("⇆ оригинал")))
                            .padding([6, 10])
                            .style(theme::card),
                    )
                    .on_press(Message::Photo(Msg::HoldOriginal(true)))
                    .on_release(Message::Photo(Msg::HoldOriginal(false)))
                    .on_exit(Message::Photo(Msg::HoldOriginal(false))),
                );
            }
            actions = actions
                .push(focus::button(
                    "photo-fit",
                    Message::Photo(Msg::Fit),
                    button(text(tr("Вписать"))).style(theme::secondary),
                ))
                .push(focus::button(
                    "photo-actual",
                    Message::Photo(Msg::Actual),
                    button(text("100 %")).style(theme::secondary),
                ));
        }
        if n != current {
            let make =
                button(text(choose("Сделать текущей", "Make current"))).style(theme::secondary);
            actions = actions.push(if busy {
                busy_tip(make, true)
            } else {
                focus::button("photo-current", Message::Photo(Msg::Continue), make)
            });
        }
        let bar = row![
            name,
            text(version_label(viewed)).font(theme::STRONG),
            text(crate::trf!("Текущая v{current}", "Current v{current}")).style(muted),
            actions,
            focus::button(
                focus::OPENER,
                Message::Photo(Msg::Export(export::Msg::Open)),
                button(text(crate::trf!("Экспорт v{n}", "Export v{n}"))).style(theme::primary)
            ),
            focus::button(
                FILE,
                Message::Photo(Msg::FileMenu),
                button(text(choose("Файл ▾", "File ▾"))).style(theme::secondary)
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .padding([10, 16]);

        let mut layers = stack![body];
        if self.file_menu != FileMenu::Closed {
            layers = layers
                .push(
                    mouse_area(space().width(Length::Fill).height(Length::Fill))
                        .on_press(Message::Photo(Msg::ConfirmDelete(false))),
                )
                .push(
                    container(opaque(self.file_actions(meta, busy)))
                        .padding([0, 16])
                        .align_right(Length::Fill),
                );
        }
        column![bar, layers].into()
    }

    fn file_actions<'a>(&self, meta: &'a PhotoMeta, busy: bool) -> Element<'a, Message> {
        let confirm = self.file_menu == FileMenu::Confirm;
        let delete = button(text(if confirm {
            tr("Удалить")
        } else {
            choose("Удалить…", "Delete…")
        }))
        .style(theme::danger);
        let delete = if busy {
            busy_tip(delete, true)
        } else {
            focus::button(
                DELETE,
                Message::Photo(if confirm {
                    Msg::ConfirmDelete(true)
                } else {
                    Msg::Delete
                }),
                delete,
            )
        };
        let buttons = row![
            focus::button(
                CANCEL,
                Message::Photo(Msg::ConfirmDelete(false)),
                button(text(tr("Отмена"))).style(theme::secondary)
            ),
            delete,
        ]
        .spacing(10);
        container(
            column![
                text(&meta.name)
                    .font(theme::STRONG)
                    .wrapping(text::Wrapping::WordOrGlyph),
                confirm.then(|| text(tr("Удалить фото и все версии?"))),
                buttons,
            ]
            .spacing(12),
        )
        .max_width(360)
        .padding(14)
        .style(theme::card)
        .into()
    }
}
