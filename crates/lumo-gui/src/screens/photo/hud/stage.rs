//! Place each sticker independently inside the fitted photo. A click on a
//! portrait selects that character, while dragging it only moves the sticker.

use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry};
use iced::{Point, Rectangle, Renderer, Size, Theme, Vector};
use lumo_imaging::hud::{Character, Hud, Layer, Switcher};

use super::{wrap, Layers, Msg};
use crate::app::Message;
use crate::cache::Picture;
use crate::geometry::contain;

/// The panel and the photo share the same R1 and portrait hit areas.
pub(super) struct SwitchPreview<'a> {
    pub picture: &'a Picture,
    pub switcher: &'a Switcher,
}

impl canvas::Program<Message> for SwitchPreview<'_> {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let p = cursor.position_in(bounds)?;
        if matches!(
            event,
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) {
            let person = self.switcher.character_at(p.x / bounds.width);
            return Some(canvas::Action::publish(wrap(Msg::Character(person))).and_capture());
        }
        None
    }

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        frame.draw_image(Rectangle::with_size(bounds.size()), &self.picture.handle);
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
}

pub(super) struct Stage<'a> {
    pub photo: &'a Picture,
    pub layers: &'a Layers,
    pub draft: &'a Hud,
    pub focus: Layer,
}

impl Stage<'_> {
    fn bounds(&self, size: Size) -> Rectangle {
        let (w, h) = (self.photo.width as f32, self.photo.height as f32);
        let (x, y, k) = contain(size.width, size.height, w, h);
        Rectangle::new(Point::new(x, y), Size::new(w * k, h * k))
    }

    fn rect(&self, photo: Rectangle, kind: Layer, layer: &Picture) -> Rectangle {
        let k = photo.width / self.photo.width as f32;
        let width = layer.width as f32 * k;
        let height = layer.height as f32 * k;
        let position = self.draft.position(kind);
        Rectangle {
            x: photo.x + (photo.width - width) * position[0],
            y: photo.y + (photo.height - height) * position[1],
            width,
            height,
        }
    }

    fn hit(&self, photo: Rectangle, point: Point) -> Option<(Layer, Rectangle)> {
        self.layers.iter().rev().find_map(|(kind, content)| {
            // The preview may still contain a sticker removed in the latest draft.
            if !self.draft.layers().any(|k| k == *kind) {
                return None;
            }
            let rect = self.rect(photo, *kind, content);
            rect.contains(point).then_some((*kind, rect))
        })
    }

    fn selected(&self, photo: Rectangle) -> Option<Rectangle> {
        self.layers
            .iter()
            .find(|(kind, _)| *kind == self.focus)
            .map(|(kind, content)| self.rect(photo, *kind, content))
    }
}

pub(super) struct Grab {
    offset: Vector,
    start: Point,
    click: Option<Character>,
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
    type State = Option<Grab>;

    fn update(
        &self,
        grab: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let photo = self.bounds(bounds.size());
        let target = match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                if !photo.contains(p) {
                    return None;
                }
                if let Some((kind, layer)) = self.hit(photo, p) {
                    let offset = p - layer.position();
                    *grab = Some(Grab {
                        offset,
                        start: p,
                        click: (kind == Layer::Switch)
                            .then(|| self.draft.switcher.character_at(offset.x / layer.width)),
                    });
                    return Some(canvas::Action::publish(wrap(Msg::Focus(kind))).and_capture());
                }
                let layer = self.selected(photo)?;
                let half = Vector::new(layer.width / 2., layer.height / 2.);
                *grab = Some(Grab {
                    offset: half,
                    start: p,
                    click: None,
                });
                p - half
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let hold = grab.as_mut()?;
                let p = cursor.position_from(bounds.position())?;
                if hold.click.is_some() && p.distance(hold.start) < 4. {
                    return Some(canvas::Action::capture());
                }
                hold.click = None;
                p - hold.offset
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(person) = grab.take()?.click {
                    return Some(
                        canvas::Action::publish(wrap(Msg::Character(person))).and_capture(),
                    );
                }
                return Some(canvas::Action::capture());
            }
            _ => return None,
        };
        let layer = self.selected(photo)?;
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
        let photo = self.bounds(bounds.size());
        let mut frame = Frame::new(renderer, bounds.size());
        frame.draw_image(photo, &self.photo.handle);
        for (kind, content) in self.layers {
            if self.draft.layers().any(|k| k == *kind) {
                frame.draw_image(self.rect(photo, *kind, content), &content.handle);
            }
        }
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
        let photo = self.bounds(bounds.size());
        if self.hit(photo, p).is_some() {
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
