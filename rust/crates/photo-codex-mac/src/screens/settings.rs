//! Settings: folder, server port, autostart, environment checks (requirements R1.4, R2.5, R3).

use iced::widget::{button, checkbox, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length, Task};
use photo_codex::doctor::Check;

use crate::app::Message;
use crate::ctx::{blocking, Ctx, Res};
use crate::screens::gallery::muted;
use crate::settings::{valid_port, Settings};
use crate::theme;

#[derive(Debug, Clone)]
pub enum Msg {
    Checks(Res<Vec<Check>>),
    Recheck,
    Port(String),
    SavePort,
    Autostart(bool),
    ChangeRoot,
}

pub struct SettingsScreen {
    pub checks: Option<Vec<Check>>,
    pub port: String,
}

pub fn run_checks(ctx: &Ctx) -> Task<Message> {
    let app = ctx.app.clone();
    Task::perform(
        blocking(move || {
            let mut checks = photo_codex::doctor::checks(&app);
            if let Some(home) = photo_codex::doctor::codex_home() {
                checks.insert(1, photo_codex::doctor::codex_login(&home));
            }
            Ok(checks)
        }),
        |r| Message::Settings(Msg::Checks(r)),
    )
}

/// `Some(port)` when the text is a usable port (1024–65535).
pub fn parse_port(s: &str) -> Option<u16> {
    s.trim().parse::<u16>().ok().filter(|p| valid_port(*p))
}

impl SettingsScreen {
    pub fn new(ctx: &Ctx, settings: &Settings) -> (Self, Task<Message>) {
        (
            Self {
                checks: None,
                port: settings.port.to_string(),
            },
            run_checks(ctx),
        )
    }

    pub fn view<'a>(&'a self, ctx: &'a Ctx, settings: &'a Settings) -> Element<'a, Message> {
        let wrap = Message::Settings;
        let folder = card(column![
            text(crate::i18n::tr("Папка Photo Codex"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            text(ctx.app.root.base().display().to_string()).style(muted),
            button(text(crate::i18n::tr("Сменить…")))
                .style(theme::secondary)
                .on_press(wrap(Msg::ChangeRoot)),
        ]);
        let port_ok = parse_port(&self.port).is_some();
        let mut server = column![
            text(crate::i18n::tr("Сервер"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            row![
                text(crate::i18n::tr("Порт")).width(80),
                text_input("8765", &self.port)
                    .style(crate::theme::input)
                    .on_input(move |s| wrap(Msg::Port(s)))
                    .on_submit(wrap(Msg::SavePort))
                    .width(110),
                button(text(crate::i18n::tr("Сохранить")))
                    .style(theme::secondary)
                    .on_press_maybe(port_ok.then_some(wrap(Msg::SavePort))),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            checkbox(settings.autostart_server)
                .style(crate::theme::checkbox)
                .label(crate::i18n::tr("Запускать сервер при старте"))
                .on_toggle(move |v| wrap(Msg::Autostart(v))),
            text(crate::i18n::tr("Сервер слушает только 127.0.0.1."))
                .size(crate::theme::SMALL)
                .style(muted),
        ]
        .spacing(10);
        if !port_ok {
            server = server.push(
                text(crate::i18n::tr("Порт — число от 1024 до 65535"))
                    .size(crate::theme::SMALL)
                    .style(muted),
            );
        }
        let mut env = column![row![
            text(crate::i18n::tr("Окружение"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            space::horizontal(),
            button(text(crate::i18n::tr("Проверить снова")))
                .style(theme::secondary)
                .on_press(wrap(Msg::Recheck))
        ]
        .align_y(Alignment::Center)]
        .spacing(8);
        match &self.checks {
            None => env = env.push(text(crate::i18n::tr("Проверяю…")).style(muted)),
            Some(checks) => {
                for c in checks {
                    let mark = if c.ok {
                        "✓"
                    } else if c.required {
                        "✖"
                    } else {
                        "⚠"
                    };
                    let mut line = column![row![
                        text(mark).width(20),
                        text(c.name).width(90),
                        text(check_detail(c)).size(12.0)
                    ]
                    .spacing(6)];
                    if !c.ok {
                        line = line.push(row![
                            space().width(116),
                            text(check_hint(c)).size(crate::theme::SMALL).style(muted)
                        ]);
                    }
                    env = env.push(line);
                }
            }
        }
        scrollable(
            column![
                text(crate::i18n::tr("Настройки"))
                    .size(crate::theme::TITLE)
                    .font(crate::theme::STRONG),
                folder,
                card(server),
                card(env)
            ]
            .spacing(16)
            .padding([20, 24])
            .max_width(820),
        )
        .height(Length::Fill)
        .into()
    }
}

fn check_detail(c: &photo_codex::doctor::Check) -> String {
    if crate::i18n::language() == crate::i18n::Language::Russian {
        return c.detail.clone();
    }
    match c.name {
        "codex" if !c.ok => "Codex CLI not found in PATH".into(),
        "login" => {
            if c.ok {
                "Signed in to Codex".into()
            } else {
                "Not signed in to Codex".into()
            }
        }
        _ if !c.ok && !c.required => format!("{}: model will download on first use", c.name),
        _ => c.detail.clone(),
    }
}
fn check_hint(c: &photo_codex::doctor::Check) -> &str {
    if crate::i18n::language() == crate::i18n::Language::Russian {
        return &c.hint;
    }
    match c.name {
        "codex" => "Install Codex CLI and run `codex login` in Terminal",
        "login" => "Run `codex login` in Terminal",
        "data" => "Choose a writable folder",
        _ => "Downloads on first use of Erase & Background",
    }
}

fn card<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding(16)
        .width(Length::Fill)
        .style(theme::card)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_below_1024_are_refused() {
        assert_eq!(parse_port("80"), None);
        assert_eq!(parse_port("abc"), None);
        assert_eq!(parse_port(" 9000 "), Some(9000));
    }
}
