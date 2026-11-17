//! Native macOS menu (requirement N6, design §7).
//!
//! Copy and paste are left to iced text fields: a menu accelerator would steal those keys.

use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Settings,
    Quit,
    Open,
    Export,
    Undo,
    Gallery,
    Styles,
    ServerStart,
    ServerStop,
    ServerOpen,
}

const ITEMS: [(Command, &str); 10] = [
    (Command::Settings, "settings"),
    (Command::Quit, "quit"),
    (Command::Open, "open"),
    (Command::Export, "export"),
    (Command::Undo, "undo"),
    (Command::Gallery, "gallery"),
    (Command::Styles, "styles"),
    (Command::ServerStart, "server-start"),
    (Command::ServerStop, "server-stop"),
    (Command::ServerOpen, "server-open"),
];

pub fn command(id: &str) -> Option<Command> {
    ITEMS.iter().find(|(_, i)| *i == id).map(|(c, _)| *c)
}

fn id(c: Command) -> &'static str {
    ITEMS
        .iter()
        .find(|(x, _)| *x == c)
        .map(|(_, i)| *i)
        .unwrap()
}

fn item(c: Command, text: &str, key: Option<Code>) -> MenuItem {
    MenuItem::with_id(
        id(c),
        text,
        true,
        key.map(|k| Accelerator::new(Modifiers::META, k)),
    )
}

/// Build the menu bar and attach it to the app. Keep the returned menu alive.
pub fn install() -> Option<Menu> {
    let app = Submenu::with_items(
        "Photo Codex",
        true,
        &[
            &PredefinedMenuItem::about(
                Some(crate::i18n::tr("О Photo Codex")),
                Some(AboutMetadata {
                    name: Some("Photo Codex".into()),
                    version: Some(env!("CARGO_PKG_VERSION").into()),
                    ..Default::default()
                }),
            ),
            &PredefinedMenuItem::separator(),
            &item(
                Command::Settings,
                crate::i18n::tr("Настройки…"),
                Some(Code::Comma),
            ),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(Some(crate::i18n::tr("Скрыть Photo Codex"))),
            &PredefinedMenuItem::hide_others(Some(crate::i18n::tr("Скрыть остальные"))),
            &PredefinedMenuItem::show_all(Some(crate::i18n::tr("Показать все"))),
            &PredefinedMenuItem::separator(),
            &item(
                Command::Quit,
                crate::i18n::tr("Выйти из Photo Codex"),
                Some(Code::KeyQ),
            ),
        ],
    )
    .ok()?;
    let file = Submenu::with_items(
        crate::i18n::tr("Файл"),
        true,
        &[
            &item(
                Command::Open,
                crate::i18n::tr("Открыть фото…"),
                Some(Code::KeyO),
            ),
            &item(
                Command::Export,
                crate::i18n::tr("Экспорт…"),
                Some(Code::KeyE),
            ),
        ],
    )
    .ok()?;
    let edit = Submenu::with_items(
        crate::i18n::tr("Правка"),
        true,
        &[&item(
            Command::Undo,
            crate::i18n::tr("Отменить штрих"),
            Some(Code::KeyZ),
        )],
    )
    .ok()?;
    let view = Submenu::with_items(
        crate::i18n::tr("Вид"),
        true,
        &[
            &item(
                Command::Gallery,
                crate::i18n::tr("Галерея"),
                Some(Code::Digit1),
            ),
            &item(
                Command::Styles,
                crate::i18n::tr("Стили"),
                Some(Code::Digit2),
            ),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::fullscreen(Some(crate::i18n::tr("Полный экран"))),
        ],
    )
    .ok()?;
    let server = Submenu::with_items(
        crate::i18n::tr("Сервер"),
        true,
        &[
            &item(
                Command::ServerStart,
                crate::i18n::tr("Запустить сервер"),
                None,
            ),
            &item(
                Command::ServerStop,
                crate::i18n::tr("Остановить сервер"),
                None,
            ),
            &PredefinedMenuItem::separator(),
            &item(
                Command::ServerOpen,
                crate::i18n::tr("Открыть в браузере"),
                None,
            ),
        ],
    )
    .ok()?;
    let window = Submenu::with_items(
        crate::i18n::tr("Окно"),
        true,
        &[&PredefinedMenuItem::minimize(Some(crate::i18n::tr(
            "Свернуть",
        )))],
    )
    .ok()?;
    let menu = Menu::with_items(&[&app, &file, &edit, &view, &server, &window]).ok()?;
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();
    Some(menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for (c, _) in ITEMS {
            assert_eq!(command(id(c)), Some(c));
        }
        assert_eq!(command("nope"), None);
    }
}
