//! Palettes and widget styles (design §7, requirement N4).

use iced::widget::{button, container};
use iced::{color, Background, Border, Color, Shadow, Theme};

/// Accent close to the web UI.
pub const ACCENT: Color = color!(0x7c5cff);
pub const RADIUS: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Light,
    Dark,
}

impl Mode {
    /// Follow macOS: dark unless the system says light.
    pub fn detect() -> Self {
        match dark_light::detect() {
            Ok(dark_light::Mode::Light) => Mode::Light,
            _ => Mode::Dark,
        }
    }
}

pub fn palette(mode: Mode) -> iced::theme::Palette {
    match mode {
        Mode::Dark => iced::theme::Palette {
            background: color!(0x141416),
            text: color!(0xececf1),
            primary: ACCENT,
            success: color!(0x3ccf7a),
            warning: color!(0xf0b429),
            danger: color!(0xff5c5c),
        },
        Mode::Light => iced::theme::Palette {
            background: color!(0xf6f6f8),
            text: color!(0x1c1c21),
            primary: ACCENT,
            success: color!(0x1f9d55),
            warning: color!(0xb7791f),
            danger: color!(0xd93636),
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
        color!(0x1e1e22)
    } else {
        Color::WHITE
    }
}

pub fn muted(theme: &Theme) -> Color {
    if is_dark(theme) {
        color!(0x9a9aa6)
    } else {
        color!(0x6b6b76)
    }
}

fn line(theme: &Theme) -> Color {
    if is_dark(theme) {
        color!(0x2a2a30)
    } else {
        color!(0xe3e3e8)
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
            color!(0x0c0c0e)
        } else {
            color!(0xe9e9ee)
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
            color: Color { a: 0.6, ..ACCENT },
        },
        ..card(theme)
    }
}

/// User message in the Codex chat.
pub fn bubble(theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(Color { a: 0.16, ..ACCENT })),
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
            background: Some(Background::Color(Color { a: 0.18, ..base })),
            text_color: Some(p.text),
            border: Border {
                radius: 8.0.into(),
                width: 1.0,
                color: base,
            },
            ..container::Style::default()
        }
    }
}

pub fn primary(theme: &Theme, status: button::Status) -> button::Style {
    rounded(button::primary(theme, status))
}
pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    rounded(button::secondary(theme, status))
}
pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    rounded(button::danger(theme, status))
}
pub fn chip(theme: &Theme, status: button::Status) -> button::Style {
    let mut style = button::secondary(theme, status);
    style.border.radius = 999.0.into();
    style
}
pub fn flat(theme: &Theme, status: button::Status) -> button::Style {
    button::text(theme, status)
}
fn rounded(mut style: button::Style) -> button::Style {
    style.border.radius = 8.0.into();
    style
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
        assert!(theme(Mode::Dark).extended_palette().is_dark);
        assert!(!theme(Mode::Light).extended_palette().is_dark);
    }
}
