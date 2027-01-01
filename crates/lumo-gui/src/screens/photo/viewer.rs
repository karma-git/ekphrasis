//! Cursor-centred zoom, independent of preview resolution.
use std::cell::Cell;
use std::time::{Duration, Instant};

use iced::mouse;
use iced::widget::{canvas, canvas::Geometry};
use iced::{Point, Rectangle, Renderer, Size, Theme, Vector};

use super::Msg;
use crate::app::Message;
use crate::cache::Picture;

#[derive(Debug, Clone, Copy)]
pub enum Event {
    Zoom(Point, f32),
    Pan(Vector),
    Toggle,
}

#[derive(Debug)]
pub struct View {
    pub zoom: f32,
    pub pan: Vector,
    pub bounds: Cell<Rectangle>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            pan: Vector::ZERO,
            bounds: Cell::new(Rectangle::default()),
        }
    }
}

pub fn fit(source: Size, viewport: Size) -> f32 {
    (viewport.width / source.width.max(1.0))
        .min(viewport.height / source.height.max(1.0))
        .max(0.0001)
}

impl View {
    pub fn reset(&mut self) {
        self.zoom = 1.0;
        self.pan = Vector::ZERO;
    }

    pub fn update(&mut self, event: Event, source: Size) {
        let bounds = self.bounds.get();
        match event {
            Event::Zoom(cursor, factor) if factor.is_finite() && factor > 0.0 => {
                let zoom = (self.zoom * factor).clamp(0.05, 64.0);
                let ratio = zoom / self.zoom;
                let relative = cursor - Point::new(bounds.width / 2.0, bounds.height / 2.0);
                self.pan = relative - (relative - self.pan) * ratio;
                self.zoom = zoom;
            }
            Event::Pan(delta) => self.pan += delta,
            Event::Toggle => {
                if (self.zoom - 1.0).abs() < 0.001 {
                    self.zoom = 1.0 / fit(source, bounds.size());
                    self.pan = Vector::ZERO;
                } else {
                    self.reset();
                }
            }
            _ => {}
        }
    }

    pub fn image_rect(&self, source: Size, viewport: Size) -> Rectangle {
        let scale = fit(source, viewport) * self.zoom;
        let size = Size::new(source.width * scale, source.height * scale);
        Rectangle::new(
            Point::new(
                (viewport.width - size.width) / 2.0 + self.pan.x,
                (viewport.height - size.height) / 2.0 + self.pan.y,
            ),
            size,
        )
    }
}

pub struct Viewer<'a> {
    pub picture: &'a Picture,
    pub source: Size,
    pub view: &'a View,
}

#[derive(Default)]
pub struct Drag {
    at: Option<Point>,
    last_click: Option<(Instant, Point)>,
}

fn publish(event: Event) -> canvas::Action<Message> {
    canvas::Action::publish(Message::Photo(Msg::View(event))).and_capture()
}

impl canvas::Program<Message> for Viewer<'_> {
    type State = Drag;

    fn update(
        &self,
        state: &mut Drag,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        self.view.bounds.set(bounds);
        match event {
            canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let point = cursor.position_in(bounds)?;
                let amount = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => *y * 0.12,
                    mouse::ScrollDelta::Pixels { y, .. } => *y * 0.005,
                };
                Some(publish(Event::Zoom(point, amount.exp())))
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let point = cursor.position_in(bounds)?;
                let now = Instant::now();
                let double = state.last_click.is_some_and(|(at, p)| {
                    now.duration_since(at) < Duration::from_millis(300) && point.distance(p) < 5.0
                });
                state.last_click = if double { None } else { Some((now, point)) };
                state.at = Some(point);
                Some(if double {
                    publish(Event::Toggle)
                } else {
                    canvas::Action::capture()
                })
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let old = state.at?;
                let next = cursor.position_from(bounds.position())?;
                state.at = Some(next);
                Some(publish(Event::Pan(next - old)))
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.at.take()?;
                Some(canvas::Action::capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _: &Drag,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        self.view.bounds.set(bounds);
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        frame.draw_image(
            self.view.image_rect(self.source, bounds.size()),
            &self.picture.handle,
        );
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &Drag,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.at.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(bounds) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_keeps_the_same_source_point_after_zoom() {
        let source = Size::new(6000.0, 4000.0);
        let viewport = Size::new(1000.0, 700.0);
        let mut view = View::default();
        view.bounds.set(Rectangle::with_size(viewport));
        let cursor = Point::new(600.0, 200.0);
        let before = view.image_rect(source, viewport);
        let at = (
            (cursor.x - before.x) / before.width,
            (cursor.y - before.y) / before.height,
        );
        view.update(Event::Zoom(cursor, 2.0), source);
        let after = view.image_rect(source, viewport);
        assert!(((cursor.x - after.x) / after.width - at.0).abs() < 0.00001);
        assert!(((cursor.y - after.y) / after.height - at.1).abs() < 0.00001);
    }

    #[test]
    fn fit_and_actual_pixels_toggle() {
        let mut view = View::default();
        let source = Size::new(6000.0, 4000.0);
        let viewport = Size::new(1000.0, 700.0);
        view.bounds.set(Rectangle::with_size(viewport));
        let rect = view.image_rect(source, viewport);
        assert!((rect.width - 1000.0).abs() < 0.01);
        assert!((rect.height - 666.6667).abs() < 0.01);
        view.update(Event::Toggle, source);
        assert!((view.image_rect(source, viewport).width - 6000.0).abs() < 0.01);
        view.update(Event::Toggle, source);
        assert_eq!(view.zoom, 1.0);
    }
}
