//! Drag the overlay within the fitted photo, ignoring the surrounding letterbox.

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry};
use iced::{Point, Rectangle, Renderer, Size, Theme, Vector};

use super::{wrap, Msg};
use crate::app::Message;
use crate::cache::Picture;
use crate::geometry::contain;

pub(super) struct Stage<'a> {
    pub photo: &'a Picture,
    pub layer: &'a Picture,
    pub position: [f32; 2],
}

impl Stage<'_> {
    fn layout(&self, size: Size) -> (Rectangle, Rectangle) {
        let (w, h) = (self.photo.width as f32, self.photo.height as f32);
        let (x, y, k) = contain(size.width, size.height, w, h);
        let photo = Rectangle::new(Point::new(x, y), Size::new(w * k, h * k));
        let width = self.layer.width as f32 * k;
        let height = self.layer.height as f32 * k;
        let layer = Rectangle {
            x: x + (photo.width - width) * self.position[0],
            y: y + (photo.height - height) * self.position[1],
            width,
            height,
        };
        (photo, layer)
    }
}

fn place(photo: Rectangle, layer: Rectangle, at: Point) -> [f32; 2] {
    let fraction = |x: f32, free: f32| {
        if free > 0. {
            (x / free).clamp(0., 1.)
        } else {
            0.5
        }
    };
    [
        fraction(at.x - photo.x, photo.width - layer.width),
        fraction(at.y - photo.y, photo.height - layer.height),
    ]
}

impl canvas::Program<Message> for Stage<'_> {
    type State = Option<Vector>;

    fn update(
        &self,
        grab: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let (photo, layer) = self.layout(bounds.size());
        let target = match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                if !photo.contains(p) {
                    return None;
                }
                if layer.contains(p) {
                    *grab = Some(p - layer.position());
                    return Some(canvas::Action::capture());
                }
                let half = Vector::new(layer.width / 2., layer.height / 2.);
                *grab = Some(half);
                p - half
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let offset = (*grab)?;
                cursor.position_from(bounds.position())? - offset
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                grab.take()?;
                return Some(canvas::Action::capture());
            }
            _ => return None,
        };
        Some(canvas::Action::publish(wrap(Msg::Move(place(photo, layer, target)))).and_capture())
    }

    fn draw(
        &self,
        _: &Self::State,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let (photo, layer) = self.layout(bounds.size());
        let mut frame = Frame::new(renderer, bounds.size());
        frame.draw_image(photo, &self.photo.handle);
        frame.draw_image(layer, &self.layer.handle);
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        grab: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if grab.is_some() {
            return mouse::Interaction::Grabbing;
        }
        let Some(p) = cursor.position_in(bounds) else {
            return mouse::Interaction::None;
        };
        let (photo, layer) = self.layout(bounds.size());
        if layer.contains(p) {
            mouse::Interaction::Grab
        } else if photo.contains(p) {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placing_uses_only_photo_space_and_clamps_at_the_edges() {
        let photo = Rectangle::new(Point::new(60., 80.), Size::new(300., 200.));
        let layer = Rectangle::with_size(Size::new(80., 40.));
        assert_eq!(place(photo, layer, Point::new(170., 160.)), [0.5, 0.5]);
        assert_eq!(place(photo, layer, Point::new(0., 0.)), [0., 0.]);
        assert_eq!(place(photo, layer, Point::new(500., 380.)), [1., 1.]);
        assert_eq!(place(photo, photo, Point::ORIGIN), [0.5, 0.5]);
    }
}
