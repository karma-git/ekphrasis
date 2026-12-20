//! Non-generative photo prompts. Text and controller artwork share one coordinate
//! system (100 units per face button) for preview, transparent PNG and full-size output.

mod buttons;
mod lettering;

use ek_core::{Error, Result};
use image::{DynamicImage, RgbaImage};
use serde::{Deserialize, Serialize};
use tiny_skia::{Color, FillRule, LineJoin, Paint, Path, Pixmap, Stroke, Transform};

pub use buttons::Button;

pub const MAX_ROWS: usize = Button::ALL.len();
pub const MAX_LABEL: usize = 60;
pub const MIN_SCALE: u16 = 40;
pub const MAX_SCALE: u16 = 250;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub label: String,
    pub button: Button,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hud {
    pub rows: Vec<Action>,
    /// Fraction of available travel, after subtracting the artwork dimensions.
    pub position: [f32; 2],
    /// Percent of the standard button diameter, which is 5% of the shorter side.
    pub scale: u16,
    pub opacity: u8,
}

impl Hud {
    pub fn new(labels: [&str; 3]) -> Self {
        Self {
            rows: labels
                .into_iter()
                .zip([Button::Square, Button::Cross, Button::Triangle])
                .map(|(label, button)| Action {
                    label: label.to_owned(),
                    button,
                })
                .collect(),
            position: [0.95, 0.95],
            scale: 100,
            opacity: 100,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if !(1..=MAX_ROWS).contains(&self.rows.len())
            || self.rows.iter().any(|r| {
                r.label.chars().count() > MAX_LABEL || r.label.chars().any(char::is_control)
            })
            || self.position.iter().any(|p| !(0.0..=1.0).contains(p))
            || !(MIN_SCALE..=MAX_SCALE).contains(&self.scale)
            || !(1..=100).contains(&self.opacity)
        {
            return Err(Error::BadInput("Invalid PS5 overlay".into()));
        }
        Ok(())
    }

    /// The transparent, tightly bounded layer only. Moving it never needs re-rendering.
    pub fn layer(&self, size: (u32, u32)) -> Result<RgbaImage> {
        self.validate()?;
        let (w, h) = (size.0 as f32, size.1 as f32);
        if w == 0.0
            || h == 0.0
            || u64::from(size.0) * u64::from(size.1) > ek_core::upload::MAX_PIXELS
        {
            return Err(Error::BadInput("Invalid PS5 canvas dimensions".into()));
        }
        let labels: Vec<_> = self
            .rows
            .iter()
            .map(|r| lettering::outline(&r.label, 56.0))
            .collect();
        let text_width = labels
            .iter()
            .flatten()
            .map(|p| p.bounds().width())
            .fold(0., f32::max);
        let button_width = self
            .rows
            .iter()
            .map(|row| row.button.width())
            .fold(0., f32::max);
        let gap = if text_width == 0. { 0. } else { 23. };
        let width = text_width + gap + button_width + 16.;
        let height = 116. + (self.rows.len() - 1) as f32 * 133.;
        let factor = (w.min(h) * self.scale as f32 / 200_000.)
            .min(w / width)
            .min(h / height);
        let mut layer = Pixmap::new(
            ((width * factor).ceil() as u32).clamp(1, size.0),
            ((height * factor).ceil() as u32).clamp(1, size.1),
        )
        .ok_or_else(|| Error::Image("Cannot allocate the PS5 layer".into()))?;
        for (index, (row, label)) in self.rows.iter().zip(labels).enumerate() {
            let y = 58. + index as f32 * 133.;
            let transform = Transform::from_scale(factor, factor);
            if let Some(label) = label {
                let b = label.bounds();
                // Centre the actual ink, including the accents in Cyrillic letters.
                let at = transform
                    .pre_translate(8. + text_width - b.right(), y - (b.top() + b.bottom()) / 2.);
                draw_white(&mut layer, &label, at, 11.);
            }
            row.button.draw(
                &mut layer,
                transform.pre_translate(width - 8. - button_width / 2., y),
            );
        }
        Ok(straight_rgba(layer, self.opacity))
    }

    /// Render once, preserving the original pixels everywhere outside the overlay.
    pub fn apply(&self, image: DynamicImage) -> Result<DynamicImage> {
        let layer = self.layer((image.width(), image.height()))?;
        let x = ((image.width() - layer.width()) as f32 * self.position[0]).round() as i64;
        let y = ((image.height() - layer.height()) as f32 * self.position[1]).round() as i64;
        let mut out = image.into_rgba8();
        image::imageops::overlay(&mut out, &layer, x, y);
        Ok(DynamicImage::ImageRgba8(out))
    }
}

// tiny-skia stores premultiplied RGBA. PNG, image::overlay and iced use straight alpha.
fn straight_rgba(pixmap: Pixmap, opacity: u8) -> RgbaImage {
    let (width, height) = (pixmap.width(), pixmap.height());
    let mut bytes = pixmap.take();
    for p in bytes.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((u16::from(*c) * 255 + a / 2) / a) as u8;
            }
        }
        p[3] = ((a * u16::from(opacity) + 50) / 100) as u8;
    }
    RgbaImage::from_raw(width, height, bytes).expect("RGBA pixmap size")
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint
}

fn draw_white(image: &mut Pixmap, path: &Path, at: Transform, outline: f32) {
    let stroke = Stroke {
        width: outline,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    image.stroke_path(path, &paint(Color::BLACK), &stroke, at, None);
    image.fill_path(path, &paint(Color::WHITE), FillRule::Winding, at, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::collections::HashSet;

    #[test]
    fn all_controls_have_distinct_transparent_light_and_dark_artwork() {
        let mut images = HashSet::new();
        for button in Button::ALL {
            let rgba = button.icon(96);
            assert_eq!(rgba.get_pixel(0, 0).0[3], 0);
            assert!(rgba.pixels().any(|p| p[3] == 255 && p[0] == 255));
            assert!(rgba.pixels().any(|p| p[3] == 255 && p[0] < 32));
            assert!(images.insert(rgba.into_raw()), "{button:?}");
        }
        assert_eq!(images.len(), 21);
    }

    #[test]
    fn text_is_left_of_the_same_button_and_blank_rows_are_icon_only() {
        let mut hud = Hud::new(["", "", ""]);
        hud.rows.truncate(1);
        let icon = hud.layer((2000, 2000)).unwrap();
        assert!(icon == Button::Square.icon(116));
        hud.rows[0].label = "Разбить окно".to_owned();
        let labeled = hud.layer((2000, 2000)).unwrap();
        assert!(labeled.width() > icon.width());
        assert_eq!(labeled.height(), icon.height());
        let dark_ink = |image: &RgbaImage, offset| {
            let p = image.get_pixel(image.width() - offset, 58);
            p[3] == 255 && p[0] < 128
        };
        // At the square's edges and centre, changing the text only shifts the origin.
        for offset in [35, 58, 81] {
            assert_eq!(dark_ink(&labeled, offset), dark_ink(&icon, offset));
        }
        assert!(dark_ink(&labeled, 35));
        assert!(!dark_ink(&labeled, 58));
    }

    #[test]
    fn overlay_respects_position_scale_alpha_and_untouched_pixels() {
        let size = (480, 320);
        let mut hud = Hud::new(["Окно", "Вскрыть", "Ключ"]);
        let default_size = hud.layer(size).unwrap().dimensions();
        hud.scale = 150;
        hud.opacity = 50;
        hud.position = [1., 0.];
        let layer = hud.layer(size).unwrap();
        assert!(layer.width() > default_size.0 && layer.height() > default_size.1);
        assert_eq!(layer.pixels().map(|p| p[3]).max(), Some(128));
        let base = RgbaImage::from_pixel(size.0, size.1, Rgba([17, 69, 34, 146]));
        let result = hud.apply(base.clone().into()).unwrap().into_rgba8();
        let mut expected = base.clone();
        image::imageops::overlay(&mut expected, &layer, (size.0 - layer.width()).into(), 0);
        assert_eq!(result.dimensions(), size);
        assert!(result == expected && result != base);
        // Pixel data under a fully transparent part of the layer is untouched.
        assert_eq!(result.get_pixel(479, 0), base.get_pixel(479, 0));
    }

    #[test]
    fn bounds_long_labels_and_rejects_bad_saved_specs() {
        let mut hud = Hud::new(["Д".repeat(MAX_LABEL).as_str(), "Й", "Ё"]);
        hud.scale = MAX_SCALE;
        for (w, h) in [(23, 1000), (600, 150), (1, 1)] {
            let layer = hud.layer((w, h)).unwrap();
            assert!(layer.width() <= w && layer.height() <= h);
        }
        assert!(hud.layer((0, 100)).is_err());
        assert!(hud.layer((u32::MAX, u32::MAX)).is_err());
        hud.position[0] = f32::NAN;
        assert!(hud.validate().is_err());
        hud.position[0] = 0.5;
        hud.rows[0].label.push('!');
        assert!(hud.validate().is_err());
        hud.rows.clear();
        assert!(hud.validate().is_err());
    }
}
