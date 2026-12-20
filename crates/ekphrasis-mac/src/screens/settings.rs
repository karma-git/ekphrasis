//! Settings: folder and environment checks (requirements R1.4, R3).

use ek_codex::runner::Role;
use ekphrasis::doctor::Check;
use ekphrasis::providers::{Config, Provider};
use iced::widget::{button, checkbox, column, container, pick_list, row, scrollable, space, text};
use iced::{Alignment, Element, Length, Task};

use crate::app::Message;
use crate::ctx::{blocking, Ctx, Res};
use crate::presets::Preset;
use crate::screens::gallery::muted;
use crate::theme;

#[derive(Debug, Clone)]
pub enum Msg {
    Checks(Res<Vec<Check>>),
    Recheck,
    ChangeRoot,
    DefaultPreset(Preset),
    Vision(Provider),
    Image(Provider),
    ImageEdits(bool),
    SaveProviders,
}

pub struct SettingsScreen {
    pub checks: Option<Vec<Check>>,
    pub providers: Config,
}

pub fn run_checks(ctx: &Ctx) -> Task<Message> {
    let app = ctx.app.clone();
    Task::perform(
        blocking(move || {
            let mut checks = ekphrasis::doctor::checks(&app);
            if checks.iter().any(|c| c.name == "codex") {
                if let Some(home) = ekphrasis::doctor::codex_home() {
                    checks.insert(1, ekphrasis::doctor::codex_login(&home));
                }
            }
            Ok(checks)
        }),
        |r| Message::Settings(Msg::Checks(r)),
    )
}

impl SettingsScreen {
    pub fn new(ctx: &Ctx) -> (Self, Task<Message>) {
        (
            Self {
                checks: None,
                providers: ctx.app.providers,
            },
            run_checks(ctx),
        )
    }

    pub fn view<'a>(&'a self, ctx: &'a Ctx, default_preset: Preset) -> Element<'a, Message> {
        let wrap = Message::Settings;
        let folder = card(column![
            text(crate::i18n::tr("Папка Ekphrasis"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            text(ctx.app.root.base().display().to_string()).style(muted),
            button(text(crate::i18n::tr("Сменить…")))
                .style(theme::secondary)
                .on_press(wrap(Msg::ChangeRoot)),
        ]);
        let mut choices = column![
            text(crate::trf!("Провайдеры ИИ", "AI providers")).size(theme::HEADING).font(theme::STRONG),
            row![
                text(crate::trf!("Рецепты, проверка и подписи", "Recipes, QA and captions")).width(260),
                pick_list(Provider::VISION, Some(self.providers.vision), |p| Message::Settings(Msg::Vision(p))),
            ].spacing(8),
            row![
                text(crate::trf!("Генерация изображений и заливка", "Image generation and fill")).width(260),
                pick_list(Provider::IMAGES, Some(self.providers.image), |p| Message::Settings(Msg::Image(p))),
            ].spacing(8),
            checkbox(self.providers.image_edits).style(theme::checkbox)
                .label(crate::trf!("Правки по запросу через генератор изображений", "Route prompt edits to the image provider"))
                .on_toggle(|v| Message::Settings(Msg::ImageEdits(v))),
            text(crate::trf!("Модели и ключи берутся из окружения. Провайдер получает выбранные фото. Возможна плата за запросы.", "Models and keys come from the environment. The selected providers receive photos and may charge for use.")).size(theme::SMALL).style(muted),
        ].spacing(10);
        for role in [Role::Vision, Role::Image] {
            let provider = self.providers.provider(role);
            if provider != Provider::Off {
                if let Err(e) = self.providers.validate(role, ctx.codex_ok) {
                    choices = choices.push(
                        text(format!("{provider} · {e}"))
                            .size(theme::SMALL)
                            .style(text::danger),
                    );
                }
            }
        }
        choices = choices.push(
            button(text(crate::trf!(
                "Сохранить и переоткрыть библиотеку",
                "Save and reopen library"
            )))
            .style(theme::primary)
            .on_press_maybe(
                (self.providers != ctx.app.providers).then_some(wrap(Msg::SaveProviders)),
            ),
        );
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
                card(column![
                    text(crate::i18n::choose("Редактор", "Editor"))
                        .size(theme::HEADING)
                        .font(theme::STRONG),
                    row![
                        text(crate::i18n::choose(
                            "При открытии фото",
                            "When opening a photo"
                        ))
                        .width(260),
                        pick_list(
                            Preset::OPTIONS,
                            Some(default_preset),
                            |p| Message::Settings(Msg::DefaultPreset(p))
                        )
                        .style(theme::pick)
                        .menu_style(theme::menu)
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(crate::i18n::choose(
                        "Пресет заполняет поле запроса. Генерация начинается после подтверждения.",
                        "The preset fills the prompt. Generation starts when you confirm."
                    ))
                    .size(theme::SMALL)
                    .style(muted),
                ]),
                card(choices),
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

fn check_detail(c: &ekphrasis::doctor::Check) -> String {
    if crate::i18n::language() == crate::i18n::Language::Russian {
        return c.detail.clone();
    }
    match c.name {
        "codex" if !c.ok => "Codex CLI not found in PATH".into(),
        "renderer" if !c.ok => "Recipe renderer ekphrasis is missing or not executable".into(),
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
fn check_hint(c: &ekphrasis::doctor::Check) -> &str {
    if crate::i18n::language() == crate::i18n::Language::Russian {
        return &c.hint;
    }
    match c.name {
        "vision" | "images" => &c.hint,
        "codex" => "Install Codex CLI and run `codex login` in Terminal",
        "renderer" => "Reinstall Ekphrasis with both the app and the CLI, then restart",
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
