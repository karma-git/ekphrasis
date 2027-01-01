//! Keyboard and pointer controls shared by Crop and Light & Color.
use std::ops::RangeInclusive;

use iced::keyboard::key::Named;
use iced::widget::canvas::{self, Frame, Geometry};
use iced::widget::{button, row, slider, stack, text};
use iced::{mouse, Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

use super::{focus, theme, tr, wrap, Message, Msg};

pub(super) fn action<'a>(
    id: &'static str,
    label: impl iced::widget::text::IntoFragment<'a>,
    msg: Msg,
    enabled: bool,
) -> Element<'a, Message> {
    let control = button(text(label)).style(theme::secondary);
    if enabled {
        focus::button(id, wrap(msg), control)
    } else {
        control.into()
    }
}

const RADIUS: f32 = 6.0;
const HEIGHT: f32 = 20.0;

pub(super) fn adjustment(
    label: &'static str,
    range: RangeInclusive<f64>,
    value: f64,
    step: f64,
    shown: String,
    change: impl Fn(f64) -> Msg + Copy + 'static,
) -> Element<'static, Message> {
    let (lo, hi) = (*range.start(), *range.end());
    let track = iced::widget::canvas(Track((value / hi) as f32))
        .width(Length::Fill)
        .height(HEIGHT);
    let handle = slider(range, value, move |v| wrap(change(v)))
        .step(step)
        .default(0.)
        .height(HEIGHT)
        .style(|theme, status| {
            let mut style = slider::default(theme, status).with_circular_handle(RADIUS);
            style.rail.backgrounds = (Color::TRANSPARENT.into(), Color::TRANSPARENT.into());
            style.handle.background = if status == slider::Status::Active {
                theme::muted(theme)
            } else {
                theme.palette().text
            }
            .into();
            style
        });
    let control = focus::input(
        label,
        stack![track, handle],
        Some(wrap(change(0.))),
        move |key, modifiers| {
            if !modifiers.is_empty() {
                return None;
            }
            let ticks = (value / step).round();
            let next = match key {
                Named::ArrowLeft | Named::ArrowDown => (ticks - 1.) * step,
                Named::ArrowRight | Named::ArrowUp => (ticks + 1.) * step,
                Named::Home => lo,
                Named::End => hi,
                Named::Backspace => 0.,
                _ => return None,
            };
            Some(wrap(change(next.clamp(lo, hi))))
        },
    );
    row![
        text(tr(label)).width(100),
        control,
        text(shown)
            .width(46)
            .align_x(iced::alignment::Horizontal::Right)
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

/// All adjustment ranges are symmetric. Match iced's handle travel, which
/// stops one radius short of each end of the rail.
struct Track(f32);

impl canvas::Program<Message> for Track {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let center = bounds.width * 0.5;
        let y = bounds.height * 0.5 - 1.5;
        let offset = self.0 * (center - RADIUS);
        frame.fill_rectangle(
            Point::new(0., y),
            Size::new(bounds.width, 3.),
            theme::muted(theme).scale_alpha(0.4),
        );
        if offset != 0. {
            frame.fill_rectangle(
                Point::new(center + offset.min(0.), y),
                Size::new(offset.abs(), 3.),
                theme::ACCENT,
            );
        }
        vec![frame.into_geometry()]
    }
}
