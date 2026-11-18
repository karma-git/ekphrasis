//! Palettes and widget styles (design §7, requirement N4).

use iced::widget::{button, container};
use iced::{color, Background, Border, Color, Shadow, Theme};

/// Darkroom safelight amber: the one accent, used for primary actions and selection only.
pub const ACCENT: Color = color!(0xeda23a);
/// Text on the accent fill.
const ON_ACCENT: Color = color!(0x1c1407);
/// Panels and cards.
pub const RADIUS: f32 = 10.0;
/// Buttons, inputs, chips.
pub const CONTROL_RADIUS: f32 = 6.0;

/// Type scale (points). macOS body is 13; titles step up by about a fourth.
pub const TEXT: f32 = 13.0;
pub const SMALL: f32 = 11.5;
pub const HEADING: f32 = 15.0;
pub const TITLE: f32 = 21.0;

/// Weight for titles and headings; the family stays the system sans.
pub const STRONG: iced::Font = iced::Font {
    weight: iced::font::Weight::Semibold,
    ..iced::Font::DEFAULT
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    /// Follow macOS: dark unless the system says light.
    /// `PHOTO_CODEX_GUI_THEME=light|dark` overrides it (handy for screenshots).
    pub fn detect() -> Self {
        match std::env::var("PHOTO_CODEX_GUI_THEME").as_deref() {
            Ok("light") => return Mode::Light,
            Ok("dark") => return Mode::Dark,
            _ => {}
        }
        match dark_light::detect() {
            Ok(dark_light::Mode::Light) => Mode::Light,
            _ => Mode::Dark,
        }
    }
}

pub fn palette(mode: Mode) -> iced::theme::Palette {
    // Neutral greys with no blue cast, so photos are judged against true grey.
    match mode {
        Mode::Dark => iced::theme::Palette {
            background: color!(0x1b1b1c),
            text: color!(0xececec),
            primary: ACCENT,
            success: color!(0x5cb87a),
            warning: color!(0xe0b04a),
            danger: color!(0xe5605a),
        },
        Mode::Light => iced::theme::Palette {
            background: color!(0xe8e8e6),
            text: color!(0x1d1d1f),
            primary: ACCENT,
            success: color!(0x2e8a4e),
            warning: color!(0xa86f0c),
            danger: color!(0xc8372f),
        },
    }
}

pub fn theme(mode: Mode) -> Theme {
    let name = match mode {
        Mode::Dark => "Photo Codex Dark",
        Mode::Light => "Photo Codex Light",
    };
    Theme::custom(name, palette(mode))
}

fn is_dark(theme: &Theme) -> bool {
    theme.extended_palette().is_dark
}

/// Surface of cards and side panels.
pub fn surface(theme: &Theme) -> Color {
    if is_dark(theme) {
        color!(0x242425)
    } else {
        color!(0xf5f5f4)
    }
}

/// Controls sitting on a surface: buttons, inputs, chips.
fn raised(theme: &Theme) -> Color {
    if is_dark(theme) {
        color!(0x303032)
    } else {
        Color::WHITE
    }
}

fn hover(theme: &Theme) -> Color {
    if is_dark(theme) {
        color!(0x3a3a3c)
    } else {
        color!(0xf0f0ee)
    }
}

pub fn muted(theme: &Theme) -> Color {
    if is_dark(theme) {
        color!(0x9d9da1)
    } else {
        color!(0x6c6c70)
    }
}

fn line(theme: &Theme) -> Color {
    if is_dark(theme) {
        color!(0x353537)
    } else {
        color!(0xd6d6d3)
    }
}

pub fn card(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(surface(theme))),
        text_color: Some(theme.palette().text),
        border: Border {
            radius: RADIUS.into(),
            width: 1.0,
            color: line(theme),
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Side panel and status bar: surface without rounding.
pub fn panel(theme: &Theme) -> container::Style {
    container::Style {
        border: Border {
            radius: 0.0.into(),
            width: 1.0,
            color: line(theme),
        },
        ..card(theme)
    }
}

/// Image stage behind photos.
pub fn stage(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(if is_dark(theme) {
            color!(0x141415)
        } else {
            color!(0xdcdcda)
        })),
        ..container::Style::default()
    }
}

/// Selected card or active version: accent outline.
pub fn selected(theme: &Theme) -> container::Style {
    container::Style {
        border: Border {
            radius: RADIUS.into(),
            width: 2.0,
            color: ACCENT,
        },
        ..card(theme)
    }
}

/// Current version in the strip: thin accent outline.
pub fn current(theme: &Theme) -> container::Style {
    container::Style {
        border: Border {
            radius: RADIUS.into(),
            width: 1.0,
            color: Color { a: 0.45, ..ACCENT },
        },
        ..card(theme)
    }
}

/// User message in the Codex chat.
pub fn bubble(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color { a: 0.14, ..ACCENT })),
        text_color: Some(theme.palette().text),
        border: Border {
            radius: RADIUS.into(),
            width: 0.0,
            color: Color::TRANSPARENT,
        },
        ..container::Style::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Error,
    Warning,
    Info,
}

pub fn banner(kind: BannerKind) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let p = theme.palette();
        let base = match kind {
            BannerKind::Error => p.danger,
            BannerKind::Warning => p.warning,
            BannerKind::Info => p.primary,
        };
        container::Style {
            background: Some(Background::Color(Color { a: 0.12, ..base })),
            text_color: Some(p.text),
            border: Border {
                radius: RADIUS.into(),
                width: 1.0,
                color: Color { a: 0.55, ..base },
            },
            ..container::Style::default()
        }
    }
}

fn control(background: Color, text: Color, border: Color) -> button::Style {
    button::Style {
        background: Some(Background::Color(background)),
        text_color: text,
        border: Border {
            radius: CONTROL_RADIUS.into(),
            width: 1.0,
            color: border,
        },
        shadow: Shadow::default(),
        snap: true,
    }
}

fn fade(c: Color, a: f32) -> Color {
    Color { a: c.a * a, ..c }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// The main action of a screen: amber fill, dark text.
pub fn primary(_theme: &Theme, status: button::Status) -> button::Style {
    let fill = match status {
        button::Status::Hovered => mix(ACCENT, Color::WHITE, 0.12),
        button::Status::Pressed => mix(ACCENT, Color::BLACK, 0.12),
        button::Status::Disabled => fade(ACCENT, 0.3),
        button::Status::Active => ACCENT,
    };
    let text = if status == button::Status::Disabled {
        fade(ON_ACCENT, 0.55)
    } else {
        ON_ACCENT
    };
    control(fill, text, Color::TRANSPARENT)
}

/// Everything else: a quiet raised control with full-contrast text.
pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let text = theme.palette().text;
    match status {
        button::Status::Active => control(raised(theme), text, line(theme)),
        button::Status::Hovered => control(hover(theme), text, line(theme)),
        button::Status::Pressed => control(line(theme), text, line(theme)),
        button::Status::Disabled => control(
            Color::TRANSPARENT,
            fade(muted(theme), 0.7),
            fade(line(theme), 0.7),
        ),
    }
}

/// Destructive: looks secondary until hovered, then shows its colour.
pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    let red = theme.palette().danger;
    let mut style = secondary(theme, status);
    if status != button::Status::Disabled {
        style.text_color = red;
    }
    if matches!(status, button::Status::Hovered | button::Status::Pressed) {
        style.background = Some(Background::Color(fade(red, 0.14)));
        style.border.color = fade(red, 0.5);
    }
    style
}

/// Presets and quick options: pill shaped, no border until hovered.
pub fn chip(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = secondary(theme, status);
    style.border.radius = 999.0.into();
    if status == button::Status::Active {
        style.border.color = Color::TRANSPARENT;
    }
    style
}

/// Text-only actions such as "← Gallery".
pub fn flat(theme: &Theme, status: button::Status) -> button::Style {
    let text = match status {
        button::Status::Hovered | button::Status::Pressed => theme.palette().text,
        button::Status::Disabled => fade(muted(theme), 0.6),
        button::Status::Active => muted(theme),
    };
    let background = if status == button::Status::Pressed {
        hover(theme)
    } else {
        Color::TRANSPARENT
    };
    control(background, text, Color::TRANSPARENT)
}

/// Segmented navigation: the current section sits on a raised plate.
pub fn tab(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        if selected {
            control(raised(theme), theme.palette().text, line(theme))
        } else {
            flat(theme, status)
        }
    }
}

/// One option of a group that is currently on: amber tint instead of a full fill.
pub fn chosen(on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        if on {
            let tint = if is_dark(theme) {
                ACCENT
            } else {
                mix(ACCENT, Color::BLACK, 0.35)
            };
            control(fade(ACCENT, 0.16), tint, fade(ACCENT, 0.55))
        } else {
            secondary(theme, status)
        }
    }
}

/// [`chosen`] with the pill shape of [`chip`].
pub fn chosen_chip(on: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let mut style = if on {
            chosen(true)(theme, status)
        } else {
            chip(theme, status)
        };
        style.border.radius = 999.0.into();
        style
    }
}

/// Radio: neutral ring, amber only on the chosen option.
pub fn radio(theme: &Theme, status: iced::widget::radio::Status) -> iced::widget::radio::Style {
    use iced::widget::radio::Status;
    let (selected, hovered) = match status {
        Status::Active { is_selected } => (is_selected, false),
        Status::Hovered { is_selected } => (is_selected, true),
    };
    iced::widget::radio::Style {
        background: Background::Color(raised(theme)),
        dot_color: ACCENT,
        border_width: 1.0,
        border_color: if selected {
            ACCENT
        } else if hovered {
            muted(theme)
        } else {
            line(theme)
        },
        text_color: None,
    }
}

/// Checkbox: neutral box, amber when checked.
pub fn checkbox(
    theme: &Theme,
    status: iced::widget::checkbox::Status,
) -> iced::widget::checkbox::Style {
    use iced::widget::checkbox::Status;
    let (checked, hovered, disabled) = match status {
        Status::Active { is_checked } => (is_checked, false, false),
        Status::Hovered { is_checked } => (is_checked, true, false),
        Status::Disabled { is_checked } => (is_checked, false, true),
    };
    let base = if checked { ACCENT } else { raised(theme) };
    iced::widget::checkbox::Style {
        background: Background::Color(if disabled { fade(base, 0.5) } else { base }),
        icon_color: ON_ACCENT,
        border: Border {
            radius: 4.0.into(),
            width: 1.0,
            color: if checked {
                ACCENT
            } else if hovered {
                muted(theme)
            } else {
                line(theme)
            },
        },
        text_color: None,
    }
}

fn field_border(theme: &Theme, focused: bool, hovered: bool) -> Border {
    Border {
        radius: CONTROL_RADIUS.into(),
        width: 1.0,
        color: if focused {
            fade(ACCENT, 0.8)
        } else if hovered {
            muted(theme)
        } else {
            line(theme)
        },
    }
}

fn field_background(theme: &Theme) -> Background {
    Background::Color(if is_dark(theme) {
        color!(0x1f1f20)
    } else {
        Color::WHITE
    })
}

/// Text fields: plain well, amber ring only while typing.
pub fn input(
    theme: &Theme,
    status: iced::widget::text_input::Status,
) -> iced::widget::text_input::Style {
    use iced::widget::text_input::Status;
    let (focused, hovered) = match status {
        Status::Focused { .. } => (true, false),
        Status::Hovered => (false, true),
        _ => (false, false),
    };
    iced::widget::text_input::Style {
        background: field_background(theme),
        border: field_border(theme, focused, hovered),
        icon: muted(theme),
        placeholder: fade(muted(theme), 0.8),
        value: if status == Status::Disabled {
            muted(theme)
        } else {
            theme.palette().text
        },
        selection: fade(ACCENT, 0.35),
    }
}

/// Multi-line fields, same look as [`input`].
pub fn editor(
    theme: &Theme,
    status: iced::widget::text_editor::Status,
) -> iced::widget::text_editor::Style {
    use iced::widget::text_editor::Status;
    let (focused, hovered) = match status {
        Status::Focused { .. } => (true, false),
        Status::Hovered => (false, true),
        _ => (false, false),
    };
    iced::widget::text_editor::Style {
        background: field_background(theme),
        border: field_border(theme, focused, hovered),
        placeholder: fade(muted(theme), 0.8),
        value: theme.palette().text,
        selection: fade(ACCENT, 0.35),
    }
}

/// Drop-downs look like secondary buttons.
pub fn pick(
    theme: &Theme,
    status: iced::widget::pick_list::Status,
) -> iced::widget::pick_list::Style {
    use iced::widget::pick_list::Status;
    let hovered = !matches!(status, Status::Active);
    iced::widget::pick_list::Style {
        text_color: theme.palette().text,
        placeholder_color: muted(theme),
        handle_color: muted(theme),
        background: Background::Color(if hovered { hover(theme) } else { raised(theme) }),
        border: field_border(theme, false, false),
    }
}

/// The open list of a drop-down.
pub fn menu(theme: &Theme) -> iced::overlay::menu::Style {
    iced::overlay::menu::Style {
        background: Background::Color(raised(theme)),
        border: Border {
            radius: CONTROL_RADIUS.into(),
            width: 1.0,
            color: line(theme),
        },
        text_color: theme.palette().text,
        selected_text_color: ON_ACCENT,
        selected_background: Background::Color(ACCENT),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.25),
            offset: iced::Vector::new(0.0, 4.0),
            blur_radius: 12.0,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_and_dark_differ_and_share_accent() {
        let (light, dark) = (palette(Mode::Light), palette(Mode::Dark));
        assert_ne!(light.background, dark.background);
        assert_ne!(light.text, dark.text);
        assert_eq!(light.primary, dark.primary);
        // Accent text must stay readable on the amber fill.
        let on = primary(&theme(Mode::Dark), button::Status::Active);
        assert_eq!(on.text_color, ON_ACCENT);
        assert!(theme(Mode::Dark).extended_palette().is_dark);
        assert!(!theme(Mode::Light).extended_palette().is_dark);
    }
}
