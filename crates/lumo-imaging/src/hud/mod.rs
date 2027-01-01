//! Non-generative photo prompts. Text and controller artwork share one coordinate
//! system (100 units per face button) for preview, transparent PNG and full-size output.

mod buttons;
pub mod pack;
use lumo_core::store::Root;
mod lettering;
mod symbols;

use image::{DynamicImage, RgbaImage};
use lumo_core::{Error, Result};
use serde::{Deserialize, Serialize};
use tiny_skia::{Color, FillRule, LineJoin, Paint, Path, Pixmap, Stroke, Transform};

pub use buttons::Button;
pub use symbols::alarm_icon;

pub const MAX_ROWS: usize = Button::ALL.len();
pub const MAX_LABEL: usize = 60;
pub const MIN_SCALE: u16 = 40;
pub const MAX_SCALE: u16 = 250;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub label: String,
    pub button: Button,
    #[serde(default)]
    pub alarm: bool,
}

impl Action {
    pub fn new(label: &str, button: Button) -> Self {
        Self {
            label: label.to_owned(),
            button,
            alarm: false,
        }
    }

    fn marker_width(&self) -> f32 {
        if !self.alarm {
            0.
        } else if self.label.trim().is_empty() {
            64.
        } else {
            89.
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Character {
    #[default]
    Jason,
    Lucia,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Sticker(usize),
    Menu,
    Switch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Menu,
    Switch,
    Both,
    Stickers,
}

impl Layout {
    pub fn visible(self, layer: Layer) -> bool {
        matches!(
            (self, layer),
            (Self::Both, Layer::Menu | Layer::Switch)
                | (Self::Menu, Layer::Menu)
                | (Self::Switch, Layer::Switch)
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Switcher {
    pub active: Character,
    pub position: [f32; 2],
    pub scale: u16,
    pub opacity: u8,
}

impl Default for Switcher {
    fn default() -> Self {
        Self {
            active: Character::Jason,
            position: [0.97, 0.95],
            scale: 100,
            opacity: 100,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hud {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stickers: Vec<pack::Sticker>,
    pub rows: Vec<Action>,
    /// Fraction of available travel, after subtracting the artwork dimensions.
    pub position: [f32; 2],
    /// Percent of the standard button diameter, which is 5% of the shorter side.
    pub scale: u16,
    pub opacity: u8,
    #[serde(default)]
    pub buttons_left: bool,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub switcher: Switcher,
}

impl Hud {
    pub fn new(labels: [&str; 3]) -> Self {
        Self {
            stickers: Vec::new(),
            rows: labels
                .into_iter()
                .zip([Button::Square, Button::Cross, Button::Triangle])
                .map(|(label, button)| Action::new(label, button))
                .collect(),
            position: [0.95, 0.95],
            scale: 100,
            opacity: 100,
            buttons_left: false,
            layout: Layout::Menu,
            switcher: Switcher::default(),
        }
    }

    pub fn car_menu(&mut self, [slim_jim, smash]: [&str; 2]) {
        self.rows = vec![
            Action::new(slim_jim, Button::Triangle),
            Action {
                alarm: true,
                ..Action::new(smash, Button::Square)
            },
        ];
        self.buttons_left = true;
    }

    pub fn layers(&self) -> impl Iterator<Item = Layer> + '_ {
        [Layer::Menu, Layer::Switch]
            .into_iter()
            .filter(|&layer| self.layout.visible(layer))
            .chain((0..self.stickers.len()).map(Layer::Sticker))
    }

    pub fn position(&self, layer: Layer) -> [f32; 2] {
        match layer {
            Layer::Sticker(i) => self.stickers[i].position,
            Layer::Menu => self.position,
            Layer::Switch => self.switcher.position,
        }
    }

    /// Positions and visibility affect composition, not the pixels of a sticker.
    pub fn same_artwork(&self, other: &Self, layer: Layer) -> bool {
        match layer {
            Layer::Sticker(i) => {
                self.stickers
                    .get(i)
                    .zip(other.stickers.get(i))
                    .is_some_and(|(a, b)| {
                        a.pack == b.pack
                            && a.asset == b.asset
                            && a.scale == b.scale
                            && a.opacity == b.opacity
                    })
            }
            Layer::Menu => {
                self.rows == other.rows
                    && self.buttons_left == other.buttons_left
                    && self.scale == other.scale
                    && self.opacity == other.opacity
            }
            Layer::Switch => {
                self.switcher.active == other.switcher.active
                    && self.switcher.scale == other.switcher.scale
                    && self.switcher.opacity == other.switcher.opacity
            }
        }
    }

    pub fn validate(&self) -> Result<()> {
        let valid = |pos: [f32; 2], scale: u16, opacity: u8| {
            pos.iter().all(|p| (0.0..=1.0).contains(p))
                && (MIN_SCALE..=MAX_SCALE).contains(&scale)
                && (1..=100).contains(&opacity)
        };
        if self.stickers.len() > pack::MAX_STICKERS
            || (self.layout == Layout::Stickers && self.stickers.is_empty())
            || self
                .stickers
                .iter()
                .any(|a| !a.valid() || !valid(a.position, a.scale, a.opacity))
            || !(1..=MAX_ROWS).contains(&self.rows.len())
            || self.rows.iter().any(|r| {
                r.label.chars().count() > MAX_LABEL || r.label.chars().any(char::is_control)
            })
            || !valid(self.position, self.scale, self.opacity)
            || !valid(
                self.switcher.position,
                self.switcher.scale,
                self.switcher.opacity,
            )
        {
            return Err(Error::BadInput("Invalid PS5 overlay".into()));
        }
        Ok(())
    }

    /// The transparent, tightly bounded layer only. Moving it never needs re-rendering.
    pub fn layer(&self, size: (u32, u32)) -> Result<RgbaImage> {
        self.render_layer(Layer::Menu, size)
    }

    pub fn render_layer(&self, layer: Layer, size: (u32, u32)) -> Result<RgbaImage> {
        self.render_layer_in(None, layer, size)
    }

    pub fn render_layer_in(
        &self,
        root: Option<&Root>,
        layer: Layer,
        size: (u32, u32),
    ) -> Result<RgbaImage> {
        self.validate()?;
        let (w, h) = (size.0 as f32, size.1 as f32);
        if w == 0.0
            || h == 0.0
            || u64::from(size.0) * u64::from(size.1) > lumo_core::upload::MAX_PIXELS
        {
            return Err(Error::BadInput("Invalid PS5 canvas dimensions".into()));
        }
        if let Layer::Sticker(i) = layer {
            let item = self
                .stickers
                .get(i)
                .ok_or_else(|| Error::BadInput("Unknown layer".into()))?;
            return item.render(
                root.ok_or_else(|| Error::BadInput("Missing overlay library".into()))?,
                size,
            );
        }
        if layer == Layer::Switch {
            return symbols::switcher(&self.switcher, size);
        }
        let labels: Vec<_> = self
            .rows
            .iter()
            .map(|r| lettering::outline(&r.label, 56.0))
            .collect();
        let content_width = labels
            .iter()
            .zip(&self.rows)
            .map(|(p, row)| p.as_ref().map_or(0., |p| p.bounds().width()) + row.marker_width())
            .fold(0., f32::max);
        let button_width = self
            .rows
            .iter()
            .map(|row| row.button.width())
            .fold(0., f32::max);
        let gap = if content_width == 0. { 0. } else { 23. };
        let width = content_width + gap + button_width + 16.;
        let height = 116. + (self.rows.len() - 1) as f32 * 133.;
        let (mut layer, transform) = canvas(size, self.scale, width, height)?;
        let (button_x, edge, direction) = if self.buttons_left {
            (8. + button_width / 2., 8. + button_width + gap, 1.)
        } else {
            (width - 8. - button_width / 2., 8. + content_width, -1.)
        };
        for (index, (row, label)) in self.rows.iter().zip(labels).enumerate() {
            let y = 58. + index as f32 * 133.;
            row.button
                .draw(&mut layer, transform.pre_translate(button_x, y));
            if row.alarm {
                symbols::alarm(
                    &mut layer,
                    transform.pre_translate(edge + direction * 32., y),
                );
            }
            if let Some(label) = label {
                let b = label.bounds();
                // Centre the actual ink, including the accents in Cyrillic letters.
                let anchor = if self.buttons_left {
                    b.left()
                } else {
                    b.right()
                };
                let x = edge + direction * row.marker_width() - anchor;
                let at = transform.pre_translate(x, y - (b.top() + b.bottom()) / 2.);
                draw_white(&mut layer, &label, at, 11.);
            }
        }
        Ok(straight_rgba(layer, self.opacity))
    }

    /// Render once, preserving the original pixels everywhere outside the overlay.
    pub fn apply(&self, image: DynamicImage) -> Result<DynamicImage> {
        self.apply_in(None, image)
    }
    pub fn apply_in(&self, root: Option<&Root>, image: DynamicImage) -> Result<DynamicImage> {
        self.validate()?;
        let mut out = image.into_rgba8();
        for kind in self.layers() {
            let layer = self.render_layer_in(root, kind, out.dimensions())?;
            let pos = self.position(kind);
            let x = ((out.width() - layer.width()) as f32 * pos[0]).round() as i64;
            let y = ((out.height() - layer.height()) as f32 * pos[1]).round() as i64;
            image::imageops::overlay(&mut out, &layer, x, y);
        }
        Ok(DynamicImage::ImageRgba8(out))
    }
}

fn canvas(size: (u32, u32), scale: u16, width: f32, height: f32) -> Result<(Pixmap, Transform)> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let factor = (w.min(h) * scale as f32 / 200_000.)
        .min(w / width)
        .min(h / height);
    let pixels = Pixmap::new(
        ((width * factor).ceil() as u32).clamp(1, size.0),
        ((height * factor).ceil() as u32).clamp(1, size.1),
    )
    .ok_or_else(|| Error::Image("Cannot allocate the PS5 layer".into()))?;
    Ok((pixels, Transform::from_scale(factor, factor)))
}

// tiny-skia stores premultiplied RGBA. PNG, image::overlay and iced use straight alpha.
fn straight_rgba(pixmap: Pixmap, opacity: u8) -> RgbaImage {
    let (width, height) = (pixmap.width(), pixmap.height());
    let mut bytes = pixmap.take();
    unpremultiply(&mut bytes, opacity);
    RgbaImage::from_raw(width, height, bytes).expect("RGBA pixmap size")
}
fn unpremultiply(bytes: &mut [u8], opacity: u8) {
    for p in bytes.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((u16::from(*c) * 255 + a / 2) / a) as u8;
            }
        }
        p[3] = ((a * u16::from(opacity) + 50) / 100) as u8;
    }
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
    fn legacy_hud_has_plain_rows_and_buttons_on_the_right() {
        let hud: Hud = serde_json::from_value(serde_json::json!({
            "rows": [{"label": "Вскрыть", "button": "square"}],
            "position": [0.95, 0.95], "scale": 100, "opacity": 100
        }))
        .unwrap();
        let mut plain = Hud::new(["Вскрыть", "", ""]);
        plain.rows.truncate(1);
        assert_eq!(hud, plain);
        assert!(hud.validate().is_ok());
    }

    #[test]
    fn alarm_stays_between_the_button_and_its_label_on_either_side() {
        let mut hud = Hud::new([""; 3]);
        hud.car_menu(["Slim Jim", "Smash window"]);
        assert_eq!(hud.rows[0].button, Button::Triangle);
        assert_eq!(hud.rows[1].button, Button::Square);
        let size = (2000, 2000);
        let is_pink = |p: &Rgba<u8>| p[0] > 220 && p[1] < 100 && p[3] == 255;
        for left in [true, false] {
            hud.buttons_left = left;
            let layer = hud.layer(size).unwrap();
            let marker_x = if left { 163 } else { layer.width() - 163 };
            assert!(is_pink(layer.get_pixel(marker_x, 185)));
            assert!(!layer
                .enumerate_pixels()
                .any(|(_, y, p)| y < 120 && is_pink(p)));
        }
        hud.rows[1].alarm = false;
        assert!(!hud.layer(size).unwrap().pixels().any(is_pink));
        assert_eq!(alarm_icon(128).get_pixel(0, 0)[3], 0);
    }

    #[test]
    fn switch_selects_a_portrait_or_toggles_on_r1_and_moves_only_its_frame() {
        let mut hud = Hud::new([""; 3]);
        assert_eq!(hud.switcher.character_at(0.1), Character::Lucia);
        assert_eq!(hud.switcher.character_at(0.43), Character::Jason);
        assert_eq!(hud.switcher.character_at(0.84), Character::Lucia);
        let size = (2000, 2000);
        let jason = hud.render_layer(Layer::Switch, size).unwrap();
        hud.switcher.active = Character::Lucia;
        assert_eq!(hud.switcher.character_at(0.1), Character::Jason);
        let lucia = hud.render_layer(Layer::Switch, size).unwrap();
        assert_eq!(jason.dimensions(), lucia.dimensions());
        assert_eq!(jason.get_pixel(0, 0)[3], 0);
        assert_eq!(jason.get_pixel(264, 8).0, [255; 4]);
        assert_eq!(lucia.get_pixel(495, 8).0, [255; 4]);
        assert_ne!(jason.get_pixel(264, 8), lucia.get_pixel(264, 8));
        assert_ne!(jason.get_pixel(495, 8), lucia.get_pixel(495, 8));
        assert_eq!(jason.get_pixel(380, 123), lucia.get_pixel(380, 123));
        assert!(lucia.get_pixel(380, 123)[0] > 240);
    }

    #[test]
    fn layers_keep_independent_bounds_and_alpha_and_round_trip() {
        let mut hud = Hud::new(["Окно", "Вскрыть", "Ключ"]);
        hud.position = [0., 0.];
        hud.switcher.position = [1., 1.];
        hud.switcher.opacity = 50;
        hud.layout = Layout::Both;
        let size = (720, 480);
        let blank = || RgbaImage::new(size.0, size.1);
        let mut expected = blank();
        let switch = hud.render_layer(Layer::Switch, size).unwrap();
        let prompts = hud.layer(size).unwrap();
        assert_eq!(switch.pixels().map(|p| p[3]).max(), Some(128));
        image::imageops::overlay(
            &mut expected,
            &switch,
            i64::from(size.0 - switch.width()),
            i64::from(size.1 - switch.height()),
        );
        hud.layout = Layout::Switch;
        assert!(hud.apply(blank().into()).unwrap().into_rgba8() == expected);
        hud.layout = Layout::Both;
        image::imageops::overlay(&mut expected, &prompts, 0, 0);
        assert!(hud.apply(blank().into()).unwrap().into_rgba8() == expected);
        let copy: Hud = serde_json::from_slice(&serde_json::to_vec(&hud).unwrap()).unwrap();
        assert_eq!(copy, hud);
        hud.switcher.scale = MAX_SCALE;
        let tiny = hud.render_layer(Layer::Switch, (1, 1)).unwrap();
        assert_eq!(tiny.dimensions(), (1, 1));
        hud.switcher.position[0] = 1.25;
        assert!(hud.validate().is_err());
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
