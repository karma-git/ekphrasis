//! Desktop commands, native macOS menu and Linux shortcuts.
//!
//! Copy and paste are left to iced text fields: a menu accelerator would steal those keys.

#[cfg(target_os = "macos")]
use muda::accelerator::{Accelerator, Code, Modifiers};
#[cfg(target_os = "macos")]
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
}

#[cfg(target_os = "macos")]
const ITEMS: [(Command, &str); 7] = [
    (Command::Settings, "settings"),
    (Command::Quit, "quit"),
    (Command::Open, "open"),
    (Command::Export, "export"),
    (Command::Undo, "undo"),
    (Command::Gallery, "gallery"),
    (Command::Styles, "styles"),
];

#[cfg(target_os = "macos")]
pub fn command(id: &str) -> Option<Command> {
    ITEMS.iter().find(|(_, i)| *i == id).map(|(c, _)| *c)
}

#[cfg(target_os = "macos")]
fn id(c: Command) -> &'static str {
    ITEMS
        .iter()
        .find(|(x, _)| *x == c)
        .map(|(_, i)| *i)
        .unwrap()
}

#[cfg(target_os = "macos")]
fn item(c: Command, text: &str, key: Option<Code>) -> MenuItem {
    MenuItem::with_id(
        id(c),
        text,
        true,
        key.map(|k| Accelerator::new(Modifiers::META, k)),
    )
}

/// Build the menu bar and attach it to the app. Keep the returned menu alive.
#[cfg(target_os = "macos")]
pub fn install() -> Option<Menu> {
    let app = Submenu::with_items(
        "Ekphrasis",
        true,
        &[
            &PredefinedMenuItem::about(
                Some(crate::i18n::tr("О Ekphrasis")),
                Some(AboutMetadata {
                    name: Some("Ekphrasis".into()),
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
            &PredefinedMenuItem::hide(Some(crate::i18n::tr("Скрыть Ekphrasis"))),
            &PredefinedMenuItem::hide_others(Some(crate::i18n::tr("Скрыть остальные"))),
            &PredefinedMenuItem::show_all(Some(crate::i18n::tr("Показать все"))),
            &PredefinedMenuItem::separator(),
            &item(
                Command::Quit,
                crate::i18n::tr("Выйти из Ekphrasis"),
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
    let window = Submenu::with_items(
        crate::i18n::tr("Окно"),
        true,
        &[&PredefinedMenuItem::minimize(Some(crate::i18n::tr(
            "Свернуть",
        )))],
    )
    .ok()?;
    let menu = Menu::with_items(&[&app, &file, &edit, &view, &window]).ok()?;
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();
    Some(menu)
}

#[cfg(target_os = "linux")]
pub fn shortcut(
    key: &iced::keyboard::Key,
    modifiers: iced::keyboard::Modifiers,
) -> Option<Command> {
    use iced::keyboard::{Key, Modifiers};
    if modifiers != Modifiers::CTRL {
        return None;
    }
    Some(match key.as_ref() {
        Key::Character(",") => Command::Settings,
        Key::Character("q") => Command::Quit,
        Key::Character("o") => Command::Open,
        Key::Character("e") => Command::Export,
        Key::Character("z") => Command::Undo,
        Key::Character("1") => Command::Gallery,
        Key::Character("2") => Command::Styles,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn shortcuts_require_only_ctrl() {
        use iced::keyboard::{Key, Modifiers};
        let key = Key::Character("o".into());
        assert_eq!(shortcut(&key, Modifiers::CTRL), Some(Command::Open));
        assert_eq!(shortcut(&key, Modifiers::empty()), None);
        assert_eq!(shortcut(&key, Modifiers::CTRL | Modifiers::ALT), None);
        assert_eq!(shortcut(&Key::Character("v".into()), Modifiers::CTRL), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ids_round_trip() {
        for (c, _) in ITEMS {
            assert_eq!(command(id(c)), Some(c));
        }
        assert_eq!(command("nope"), None);
    }
}
