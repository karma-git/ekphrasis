//! The alarm is drawn next to its row's button. The character switch is a
//! separate sticker, so moving either layer leaves the other one in place.

use std::sync::LazyLock;

use image::RgbaImage;
use lumo_core::Result;
use tiny_skia::{
    Color, FillRule, FilterQuality, IntSize, LineJoin, Path, PathBuilder, Pixmap, PixmapPaint,
    Rect, Stroke, Transform,
};

use super::{canvas, paint, straight_rgba, Button, Character, Switcher};

fn stroke(image: &mut Pixmap, path: &Path, at: Transform, color: Color, width: f32) {
    image.stroke_path(
        path,
        &paint(color),
        &Stroke {
            width,
            line_join: LineJoin::Round,
            ..Stroke::default()
        },
        at,
        None,
    );
}

pub(super) fn alarm(image: &mut Pixmap, at: Transform) {
    let mut shield = PathBuilder::new();
    shield.move_to(0., -31.);
    shield.line_to(25., -22.);
    shield.line_to(25., -3.);
    shield.cubic_to(25., 14., 14., 25., 0., 33.);
    shield.cubic_to(-14., 25., -25., 14., -25., -3.);
    shield.line_to(-25., -22.);
    shield.close();
    let shield = shield.finish().unwrap();
    let pink = Color::from_rgba8(255, 62, 99, 255);
    let dark = Color::from_rgba8(74, 8, 24, 255);
    stroke(image, &shield, at, Color::from_rgba8(255, 41, 79, 45), 15.);
    stroke(image, &shield, at, Color::from_rgba8(25, 3, 10, 230), 10.);
    image.fill_path(&shield, &paint(dark), FillRule::Winding, at, None);
    stroke(image, &shield, at, pink, 6.);
    let mut mark = PathBuilder::new();
    mark.move_to(-5., -15.);
    mark.line_to(5., -15.);
    mark.line_to(3.5, 4.);
    mark.line_to(-3.5, 4.);
    mark.close();
    mark.push_circle(0., 12., 4.5);
    image.fill_path(
        &mark.finish().unwrap(),
        &paint(pink),
        FillRule::Winding,
        at,
        None,
    );
}

pub fn alarm_icon(side: u16) -> RgbaImage {
    let side = side.clamp(1, 2048) as u32;
    let mut icon = Pixmap::new(side, side).expect("bounded icon size");
    let scale = side as f32 / 88.;
    alarm(
        &mut icon,
        Transform::from_scale(scale, scale).pre_translate(44., 43.),
    );
    straight_rgba(icon, 100)
}

// Decode the bundled artwork only on first use. Downsample premultiplied
// pixels so transparent edges stay crisp at small preview sizes.
static PORTRAITS: LazyLock<Vec<Pixmap>> = LazyLock::new(|| {
    let bytes = include_bytes!("../../assets/hud/jason-lucia.webp");
    let mut rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::WebP)
        .expect("bundled character portraits")
        .into_rgba8();
    for pixel in rgba.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for c in &mut pixel.0[..3] {
            *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
        }
    }
    let mut levels = Vec::new();
    loop {
        let (w, h) = rgba.dimensions();
        let next = (h > 48).then(|| image::imageops::thumbnail(&rgba, (h / 2) * 2, h / 2));
        let size = IntSize::from_wh(w, h).unwrap();
        levels.push(Pixmap::from_vec(rgba.into_raw(), size).unwrap());
        let Some(smaller) = next else { break };
        rgba = smaller;
    }
    levels
});

fn heart(image: &mut Pixmap, at: Transform) {
    let mut path = PathBuilder::new();
    path.move_to(0., 26.);
    path.cubic_to(-9., 18., -29., 6., -29., -10.);
    path.cubic_to(-29., -27., -10., -31., 0., -17.);
    path.cubic_to(10., -31., 29., -27., 29., -10.);
    path.cubic_to(29., 6., 9., 18., 0., 26.);
    path.close();
    let heart = path.finish().unwrap();
    stroke(image, &heart, at, Color::from_rgba8(33, 5, 24, 255), 10.);
    image.fill_path(
        &heart,
        &paint(Color::from_rgba8(255, 59, 144, 255)),
        FillRule::Winding,
        at,
        None,
    );
    stroke(image, &heart, at, Color::from_rgba8(255, 149, 194, 255), 2.);
}

const TILE: f32 = 230.;
const LEFT: f32 = 150.;
const MARGIN: f32 = 8.;
const WIDTH: f32 = LEFT + TILE * 2. + MARGIN;

impl Switcher {
    /// Hit testing uses the exact same proportions as the exported sticker.
    pub fn character_at(&self, x_fraction: f32) -> Character {
        let x = WIDTH * x_fraction;
        if x < LEFT {
            match self.active {
                Character::Jason => Character::Lucia,
                Character::Lucia => Character::Jason,
            }
        } else if x < LEFT + TILE {
            Character::Jason
        } else {
            Character::Lucia
        }
    }
}

pub(super) fn switcher(spec: &Switcher, size: (u32, u32)) -> Result<RgbaImage> {
    let (mut layer, transform) = canvas(size, spec.scale, WIDTH, TILE + MARGIN * 2.)?;
    let center = MARGIN + TILE / 2.;
    Button::R1.draw(
        &mut layer,
        transform.pre_translate(59., center).pre_scale(0.75, 0.75),
    );
    let tiles = transform.pre_translate(LEFT, MARGIN);
    let frame = Rect::from_xywh(0., 0., TILE, TILE).unwrap();
    let border = PathBuilder::from_rect(frame);
    let active = if spec.active == Character::Jason {
        0.
    } else {
        TILE
    };
    for x in [0., TILE] {
        let at = tiles.pre_translate(x, 0.);
        let background = if x == active {
            Color::from_rgba8(65, 62, 67, 225)
        } else {
            Color::from_rgba8(9, 8, 13, 175)
        };
        layer.fill_rect(frame, &paint(background), at, None);
    }
    let source = PORTRAITS
        .iter()
        .rev()
        .find(|p| p.height() as f32 >= TILE * transform.sy)
        .unwrap_or(&PORTRAITS[0]);
    let ratio = TILE / source.height() as f32;
    let ink = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    layer.draw_pixmap(
        0,
        0,
        source.as_ref(),
        &ink,
        tiles.pre_scale(ratio, ratio),
        None,
    );
    for x in [0., TILE] {
        let at = tiles.pre_translate(x, 0.);
        if x != active {
            layer.fill_rect(frame, &paint(Color::from_rgba8(10, 6, 18, 65)), at, None);
        }
        stroke(
            &mut layer,
            &border,
            at,
            Color::from_rgba8(9, 7, 12, 233),
            10.,
        );
    }
    stroke(
        &mut layer,
        &border,
        tiles.pre_translate(active, 0.),
        Color::WHITE,
        5.,
    );
    heart(&mut layer, tiles.pre_translate(TILE, TILE / 2.));
    Ok(straight_rgba(layer, spec.opacity))
}
