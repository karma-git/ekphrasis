//! Original scalable controller symbols. All geometry is centred around (0, 0).

use serde::{Deserialize, Serialize};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Path, PathBuilder, Pixmap, Stroke, Transform};

use super::{draw_white, lettering, paint, straight_rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Button {
    Cross,
    Circle,
    Square,
    Triangle,
    L1,
    L2,
    L3,
    R1,
    R2,
    R3,
    Up,
    Right,
    Down,
    Left,
    LeftStick,
    RightStick,
    Touchpad,
    Options,
    Create,
    Ps,
    Mute,
}

impl Button {
    pub const ALL: [Self; 21] = [
        Self::Cross,
        Self::Circle,
        Self::Square,
        Self::Triangle,
        Self::L1,
        Self::L2,
        Self::L3,
        Self::Up,
        Self::Right,
        Self::Down,
        Self::Left,
        Self::R1,
        Self::R2,
        Self::R3,
        Self::LeftStick,
        Self::RightStick,
        Self::Touchpad,
        Self::Options,
        Self::Create,
        Self::Ps,
        Self::Mute,
    ];

    pub(super) fn width(self) -> f32 {
        match self {
            Self::L1 | Self::L2 | Self::R1 | Self::R2 | Self::Touchpad => 136.,
            _ => 100.,
        }
    }

    /// Transparent standalone icon for the picker and downloadable asset pack.
    pub fn icon(self, height: u16) -> image::RgbaImage {
        let height = height.clamp(1, 2048) as u32;
        let scale = height as f32 / 116.;
        let width = ((self.width() + 16.) * scale).ceil() as u32;
        let mut pixmap = Pixmap::new(width, height).expect("bounded icon size");
        let at = Transform::from_scale(scale, scale)
            .post_translate(width as f32 / 2., height as f32 / 2.);
        self.draw(&mut pixmap, at);
        straight_rgba(pixmap, 100)
    }

    pub(super) fn draw(self, image: &mut Pixmap, at: Transform) {
        use Button::*;
        let plate = match self {
            L1 | R1 => rounded_rect(130., 77., 15.),
            L2 | R2 => {
                let mut p = PathBuilder::new();
                p.move_to(-64., 30.);
                p.line_to(-59., -10.);
                p.cubic_to(-53., -59., 53., -59., 59., -10.);
                p.line_to(64., 30.);
                p.quad_to(66., 45., 50., 45.);
                p.line_to(-50., 45.);
                p.quad_to(-66., 45., -64., 30.);
                p.close();
                p.finish().unwrap()
            }
            Touchpad => rounded_rect(130., 82., 12.),
            _ => circle(47.),
        };
        draw_white(image, &plate, at, 9.);

        let ink = paint(Color::from_rgba8(16, 16, 18, 255));
        let mut stroke = |path: Path, width: f32| {
            let style = Stroke {
                width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            image.stroke_path(&path, &ink, &style, at, None);
        };
        let centre = |text, cap| {
            let path = lettering::outline(text, cap).unwrap();
            let b = path.bounds();
            path.transform(Transform::from_translate(
                -(b.left() + b.right()) / 2.,
                -(b.top() + b.bottom()) / 2.,
            ))
            .unwrap()
        };
        match self {
            Cross => {
                stroke(line(&[(-21., -21.), (21., 21.)]), 10.);
                stroke(line(&[(21., -21.), (-21., 21.)]), 10.);
            }
            Circle => stroke(circle(27.), 9.),
            Square => stroke(rounded_rect(46., 46., 1.), 9.),
            Triangle => stroke(line(&[(0., -29.), (30., 22.), (-30., 22.), (0., -29.)]), 9.),
            Options => {
                for y in [-16., 0., 16.] {
                    stroke(line(&[(-22., y), (22., y)]), 7.);
                }
            }
            Create => {
                stroke(line(&[(0., -27.), (0., -5.)]), 8.);
                stroke(line(&[(-26., -13.), (-14., 4.)]), 8.);
                stroke(line(&[(26., -13.), (14., 4.)]), 8.);
                stroke(line(&[(-14., 21.), (14., 21.)]), 8.);
            }
            Mute => {
                stroke(
                    rounded_rect(21., 39., 10.)
                        .transform(Transform::from_translate(0., -9.))
                        .unwrap(),
                    6.,
                );
                let mut p = PathBuilder::new();
                p.move_to(-21., -3.);
                p.cubic_to(-21., 27., 21., 27., 21., -3.);
                stroke(p.finish().unwrap(), 6.);
                stroke(line(&[(0., 20.), (0., 29.)]), 6.);
                stroke(line(&[(-25., 24.), (25., -24.)]), 7.);
            }
            Touchpad => {
                let mut p = PathBuilder::new();
                for y in [-17., 0., 17.] {
                    for x in -2..=2 {
                        p.push_circle(x as f32 * 20., y, 4.);
                    }
                }
                image.fill_path(&p.finish().unwrap(), &ink, FillRule::Winding, at, None);
            }
            Up | Right | Down | Left => {
                let angle = match self {
                    Right => 90.,
                    Down => 180.,
                    Left => 270.,
                    _ => 0.,
                };
                let arrow = line(&[
                    (-27., 0.),
                    (0., -29.),
                    (27., 0.),
                    (11., 0.),
                    (11., 25.),
                    (-11., 25.),
                    (-11., 0.),
                    (-27., 0.),
                ]);
                image.fill_path(&arrow, &ink, FillRule::Winding, at.pre_rotate(angle), None);
            }
            LeftStick | RightStick => {
                stroke(circle(34.), 5.);
                let label = if self == LeftStick { "L" } else { "R" };
                image.fill_path(&centre(label, 37.), &ink, FillRule::Winding, at, None);
            }
            L1 | L2 | L3 | R1 | R2 | R3 | Ps => {
                let label = match self {
                    L1 => "L1",
                    L2 => "L2",
                    L3 => "L3",
                    R1 => "R1",
                    R2 => "R2",
                    R3 => "R3",
                    _ => "PS",
                };
                let cap = if self.width() > 100. { 48. } else { 41. };
                image.fill_path(&centre(label, cap), &ink, FillRule::Winding, at, None);
            }
        }
    }
}

fn line(points: &[(f32, f32)]) -> Path {
    let mut path = PathBuilder::new();
    path.move_to(points[0].0, points[0].1);
    for &(x, y) in &points[1..] {
        path.line_to(x, y);
    }
    path.finish().unwrap()
}

fn circle(radius: f32) -> Path {
    PathBuilder::from_circle(0., 0., radius).unwrap()
}

fn rounded_rect(width: f32, height: f32, r: f32) -> Path {
    let (x, y) = (width / 2., height / 2.);
    let mut path = PathBuilder::new();
    path.move_to(-x + r, -y);
    path.line_to(x - r, -y);
    path.quad_to(x, -y, x, -y + r);
    path.line_to(x, y - r);
    path.quad_to(x, y, x - r, y);
    path.line_to(-x + r, y);
    path.quad_to(-x, y, -x, y - r);
    path.line_to(-x, -y + r);
    path.quad_to(-x, -y, -x + r, -y);
    path.close();
    path.finish().unwrap()
}
