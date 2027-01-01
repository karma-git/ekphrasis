//! crate::i18n::tr("✂ Инструменты"): crop frame, rotation, light and colour, size (requirement R7, design §6.4).

use std::sync::Arc;

use ::image::DynamicImage;
use iced::mouse;
use iced::widget::canvas::{self, Frame as CanvasFrame, Geometry, Path, Stroke};
use iced::widget::{
    button, canvas as canvas_widget, column, container, image, mouse_area, row, scrollable, slider,
    space, stack, text, text_editor, text_input, Row,
};
use iced::{
    Alignment, Color, ContentFit, Element, Length, Point, Rectangle, Renderer, Size, Task, Theme,
};
use lumo_core::meta::PhotoMeta;
use lumo_imaging::ops::{parse_ops, Adj, Crop, Ops, ADJ_RANGES};
use serde_json::{json, Map, Value};

use super::Msg as PhotoMsg;
use crate::app::Message;
use crate::cache::{rgba_handle, Picture};
use crate::ctx::{blocking, Ctx, Res};
use crate::geometry::{self, contain, drag, frame_to_crop, full_frame, Frame, Grip};
use crate::screens::gallery::muted;
use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Aspect {
    Free,
    Original,
    Ratio(u32, u32),
}

pub const ASPECTS: [(Aspect, &str); 8] = [
    (Aspect::Free, "Свободно"),
    (Aspect::Original, "Как в оригинале"),
    (Aspect::Ratio(1, 1), "1:1"),
    (Aspect::Ratio(4, 5), "4:5"),
    (Aspect::Ratio(3, 2), "3:2"),
    (Aspect::Ratio(2, 3), "2:3"),
    (Aspect::Ratio(16, 9), "16:9"),
    (Aspect::Ratio(9, 16), "9:16"),
];

#[derive(Debug, Clone)]
pub struct Base {
    key: (String, u32),
    image: Arc<DynamicImage>,
    size: (u32, u32),
    recipe: Option<(u32, String)>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Base(Res<Base>),
    EditRecipe(text_editor::Action),
    RenderRecipe,
    Rendered((String, u32), u64, Res<Picture>),
    RotLeft,
    RotRight,
    FlipH,
    FlipV,
    ResetGeom,
    Straighten(f64),
    Aspect(Aspect),
    Frame(Frame),
    Smart,
    SmartDone(Res<Crop>),
    Slider(usize, f64),
    ResetSlider(usize),
    Auto,
    AutoDone(Res<Adj>),
    ResetAdj,
    ResetAll,
    MaxSide(String),
    Apply,
    Applied(Res<PhotoMeta>),
}

fn wrap(m: Msg) -> Message {
    Message::Photo(PhotoMsg::Tools(m))
}

fn render_preview(base: &DynamicImage, ops: &Ops, adj: &Adj) -> Picture {
    let im = lumo_imaging::geometry::rotated_canvas(base, ops);
    let im = lumo_imaging::adjust::adjust_image(im, adj);
    Picture {
        handle: rgba_handle(&im),
        width: im.width(),
        height: im.height(),
    }
}

#[derive(Default)]
pub struct Tools {
    key: Option<(String, u32)>,
    base: Option<Arc<DynamicImage>>,
    /// Full size of the shown version.
    source: (u32, u32),
    rot_quarter: f64,
    pub straighten: f64,
    flip_h: bool,
    flip_v: bool,
    aspect: Option<Aspect>,
    pub frame: Option<Frame>,
    pub adj: [f64; 8],
    max_side: String,
    recipe: text_editor::Content,
    recipe_parent: Option<u32>,
    preview: Option<Picture>,
    /// Render requests: the newest generation wins; one render runs at a time.
    generation: u64,
    rendering: bool,
    pub stale: bool,
    pub renders: u64,
    busy: bool,
}

impl Tools {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn open(&mut self, ctx: &Ctx, pid: &str, n: u32) -> Task<Message> {
        if self.key.as_ref() == Some(&(pid.to_owned(), n)) {
            return Task::none();
        }
        self.reset();
        self.key = Some((pid.to_owned(), n));
        let (app, pid) = (ctx.app.clone(), pid.to_owned());
        Task::perform(
            blocking(move || {
                let base = lumo::service::preview_base(&app, &pid, n)?;
                let meta = app.root.load_meta(&pid)?;
                let v = lumo_core::store::version(&meta, n)?;
                let size = lumo::service::source_size(&app, &pid, n)?;
                let recipe = v
                    .parent
                    .zip(lumo_imaging::tools::saved_recipe(v))
                    .map(|(parent, value)| (parent, format!("{value:#}")));
                Ok(Base {
                    key: (pid, n),
                    image: Arc::new(base),
                    size,
                    recipe,
                })
            }),
            |r| wrap(Msg::Base(r)),
        )
    }

    pub fn rotate(&self) -> f64 {
        let r = (self.rot_quarter + self.straighten).rem_euclid(360.0);
        if r.abs() < 1e-9 {
            0.0
        } else {
            r
        }
    }

    fn aspect_value(&self) -> Option<f64> {
        match self.aspect.unwrap_or(Aspect::Free) {
            Aspect::Free => None,
            Aspect::Original => {
                let (w, h) = (f64::from(self.source.0), f64::from(self.source.1));
                Some(if self.rot_quarter % 180.0 != 0.0 {
                    h / w
                } else {
                    w / h
                })
            }
            Aspect::Ratio(a, b) => Some(f64::from(a) / f64::from(b)),
        }
    }

    fn adj_json(&self) -> Value {
        let mut m = Map::new();
        for (i, (key, ..)) in ADJ_RANGES.iter().enumerate() {
            if self.adj[i] != 0.0 {
                m.insert((*key).into(), json!(self.adj[i]));
            }
        }
        Value::Object(m)
    }

    /// The ops the web form would send, normalized by the same parser (requirement R7.9).
    pub fn ops(&self) -> Ops {
        let crop = self
            .frame
            .and_then(|f| frame_to_crop(f, self.aspect_value()));
        let max_side = self.max_side.trim().parse::<u32>().ok();
        let raw = json!({
            "rotate": self.rotate(),
            "flip_h": self.flip_h,
            "flip_v": self.flip_v,
            "crop": crop.map(|c| json!({"x":c.x,"y":c.y,"w":c.w,"h":c.h,"aspect":c.aspect})),
            "max_side": max_side,
            "adj": self.adj_json(),
        });
        parse_ops(&raw).unwrap_or_default()
    }

    fn geometry_changed(&mut self) -> Task<Message> {
        let (w, h) = (f64::from(self.source.0), f64::from(self.source.1));
        if w > 0.0 {
            self.frame = Some(full_frame(w, h, self.rotate(), self.aspect_value()));
        }
        self.render()
    }

    /// Ask for a new preview; while one renders, only the newest request is kept.
    fn render(&mut self) -> Task<Message> {
        self.generation += 1;
        if self.rendering {
            self.stale = true;
            return Task::none();
        }
        let (Some(key), Some(base)) = (self.key.clone(), self.base.clone()) else {
            return Task::none();
        };
        self.rendering = true;
        self.stale = false;
        self.renders += 1;
        let ops = Ops {
            rotate: self.rotate(),
            flip_h: self.flip_h,
            flip_v: self.flip_v,
            ..Ops::default()
        };
        let adj = parse_ops(&json!({"adj": self.adj_json()}))
            .map(|o| o.adj)
            .unwrap_or_default();
        let generation = self.generation;
        Task::perform(
            blocking(move || Ok(render_preview(&base, &ops, &adj))),
            move |r| wrap(Msg::Rendered(key, generation, r)),
        )
    }

    pub fn update(&mut self, ctx: &Ctx, pid: &str, n: u32, _next: u32, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Base(Ok(base)) => {
                if self.key.as_ref() != Some(&base.key) {
                    return Task::none();
                }
                self.base = Some(base.image);
                self.source = base.size;
                if let Some((parent, recipe)) = base.recipe {
                    self.recipe_parent = Some(parent);
                    self.recipe = text_editor::Content::with_text(&recipe);
                }
                self.geometry_changed()
            }
            Msg::Base(Err(e)) => Task::done(Message::error(e)),
            // Generation numbers restart when selecting another version.
            Msg::Rendered(key, ..) if self.key.as_ref() != Some(&key) => Task::none(),
            Msg::Rendered(_, generation, r) => {
                self.rendering = false;
                match r {
                    Ok(p) => self.preview = Some(p),
                    Err(e) => return Task::done(Message::error(e)),
                }
                if self.stale || generation != self.generation {
                    self.render()
                } else {
                    Task::none()
                }
            }
            Msg::RotLeft => {
                self.rot_quarter = (self.rot_quarter + 270.0) % 360.0;
                self.geometry_changed()
            }
            Msg::RotRight => {
                self.rot_quarter = (self.rot_quarter + 90.0) % 360.0;
                self.geometry_changed()
            }
            Msg::FlipH => {
                self.flip_h = !self.flip_h;
                self.geometry_changed()
            }
            Msg::FlipV => {
                self.flip_v = !self.flip_v;
                self.geometry_changed()
            }
            Msg::ResetGeom => {
                self.rot_quarter = 0.0;
                self.straighten = 0.0;
                self.flip_h = false;
                self.flip_v = false;
                self.aspect = None;
                self.geometry_changed()
            }
            Msg::Straighten(v) => {
                self.straighten = (v * 10.0).round() / 10.0;
                self.geometry_changed()
            }
            Msg::Aspect(a) => {
                self.aspect = Some(a);
                self.geometry_changed()
            }
            Msg::Frame(f) => {
                self.frame = Some(f);
                Task::none()
            }
            Msg::Smart => {
                // Free: keep the current frame's proportions, like the web.
                let aspect = self.aspect_value().or_else(|| {
                    let p = self.preview.as_ref()?;
                    let f = self.frame?;
                    Some(f.w * f64::from(p.width) / (f.h * f64::from(p.height)))
                });
                let Some(aspect) = aspect else {
                    return Task::none();
                };
                self.busy = true;
                let ops = Ops {
                    rotate: self.rotate(),
                    flip_h: self.flip_h,
                    flip_v: self.flip_v,
                    ..Ops::default()
                };
                let (app, pid) = (ctx.app.clone(), pid.to_owned());
                Task::perform(
                    blocking(move || lumo::service::smart_crop(&app, &pid, n, &ops, aspect)),
                    |r| wrap(Msg::SmartDone(r)),
                )
            }
            Msg::SmartDone(r) => {
                self.busy = false;
                match r {
                    Ok(c) => {
                        self.frame = Some(Frame {
                            x: c.x,
                            y: c.y,
                            w: c.w,
                            h: c.h,
                        });
                        Task::none()
                    }
                    Err(e) => Task::done(Message::error(e)),
                }
            }
            Msg::Slider(i, v) => {
                if let Some(slot) = self.adj.get_mut(i) {
                    *slot = v;
                }
                self.render()
            }
            Msg::ResetSlider(i) => {
                if let Some(slot) = self.adj.get_mut(i) {
                    *slot = 0.0;
                }
                self.render()
            }
            Msg::Auto => {
                self.busy = true;
                let (app, pid) = (ctx.app.clone(), pid.to_owned());
                Task::perform(
                    blocking(move || lumo::service::auto_adj(&app, &pid, n)),
                    |r| wrap(Msg::AutoDone(r)),
                )
            }
            Msg::AutoDone(r) => {
                self.busy = false;
                match r {
                    Ok(adj) => {
                        for (i, (key, ..)) in ADJ_RANGES.iter().enumerate() {
                            if adj.0.iter().any(|(k, _)| k == key) {
                                self.adj[i] = adj.get(key);
                            }
                        }
                        self.render()
                    }
                    Err(e) => Task::done(Message::error(e)),
                }
            }
            Msg::ResetAdj => {
                self.adj = [0.0; 8];
                self.render()
            }
            Msg::ResetAll => {
                let key = self.key.take();
                self.reset();
                match key {
                    Some((pid, n)) => self.open(ctx, &pid, n),
                    None => Task::none(),
                }
            }
            Msg::MaxSide(s) => {
                self.max_side = s.chars().filter(char::is_ascii_digit).collect();
                Task::none()
            }
            Msg::EditRecipe(action) => {
                self.recipe.perform(action);
                Task::none()
            }
            Msg::RenderRecipe => {
                let (app, pid) = (ctx.app.clone(), pid.to_owned());
                let replay = self.recipe_parent.is_some();
                let input = self.recipe.text();
                self.busy = true;
                Task::perform(
                    blocking(move || {
                        use lumo_imaging::tools::RecipeEdit;
                        let recipe: Value = serde_json::from_str(&input)?;
                        let edit = if replay {
                            RecipeEdit::Replay {
                                version: n,
                                replacement: Some(&recipe),
                            }
                        } else {
                            RecipeEdit::New {
                                base: Some(n),
                                recipe: &recipe,
                            }
                        };
                        lumo::service::apply_recipe(&app, &pid, edit)
                    }),
                    |r| wrap(Msg::Applied(r)),
                )
            }
            Msg::Apply => {
                let ops = self.ops();
                if ops.is_noop() {
                    return Task::done(Message::warning(crate::i18n::tr("Нет изменений")));
                }
                self.busy = true;
                let (app, pid) = (ctx.app.clone(), pid.to_owned());
                Task::perform(
                    blocking(move || lumo::service::apply_tools(&app, &pid, n, &ops)),
                    |r| wrap(Msg::Applied(r)),
                )
            }
            Msg::Applied(r) => {
                self.busy = false;
                match r {
                    Ok(meta) => {
                        self.reset();
                        Task::batch([
                            Task::done(Message::Photo(PhotoMsg::Loaded(Ok(meta.clone())))),
                            Task::done(Message::Photo(PhotoMsg::Show(meta.current))),
                        ])
                    }
                    Err(e) => Task::done(Message::error(e)),
                }
            }
        }
    }

    pub fn stage(&self) -> Element<'_, Message> {
        let Some(p) = &self.preview else {
            return container(text(crate::i18n::tr("Готовлю превью…")).style(muted))
                .center(Length::Fill)
                .into();
        };
        let crop = CropCanvas {
            width: p.width as f32,
            height: p.height as f32,
            frame: self.frame.unwrap_or(Frame::FULL),
            aspect: self.aspect_value(),
        };
        stack![
            image(p.handle.clone())
                .content_fit(ContentFit::Contain)
                .width(Length::Fill)
                .height(Length::Fill),
            canvas_widget(crop).width(Length::Fill).height(Length::Fill)
        ]
        .into()
    }

    pub fn pane<'a>(
        &'a self,
        _ctx: &'a Ctx,
        shown: u32,
        next: u32,
        busy: bool,
    ) -> Element<'a, Message> {
        let geom = row![
            button(text("⟲ 90°"))
                .style(theme::secondary)
                .on_press(wrap(Msg::RotLeft)),
            button(text("⟳ 90°"))
                .style(theme::secondary)
                .on_press(wrap(Msg::RotRight)),
            button(text("⇋"))
                .style(theme::secondary)
                .on_press(wrap(Msg::FlipH)),
            button(text("⇅"))
                .style(theme::secondary)
                .on_press(wrap(Msg::FlipV)),
            space::horizontal(),
            button(text(crate::i18n::tr("сброс")).size(12.0))
                .style(theme::chip)
                .on_press(wrap(Msg::ResetGeom)),
        ]
        .spacing(6);
        let straighten = row![
            text(crate::i18n::tr("Горизонт")).width(110),
            mouse_area(
                slider(-45.0..=45.0, self.straighten, |v| wrap(Msg::Straighten(v))).step(0.1)
            )
            .on_double_click(wrap(Msg::Straighten(0.0))),
            text(format!("{:.1}°", self.straighten)).width(52)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut aspects = Row::new().spacing(6);
        let current = self.aspect.unwrap_or(Aspect::Free);
        for (a, label) in ASPECTS {
            aspects = aspects.push(
                button(text(crate::i18n::tr(label)).size(crate::theme::SMALL))
                    .style(theme::chosen_chip(a == current))
                    .on_press(wrap(Msg::Aspect(a))),
            );
        }
        let frame_section = column![
            text(crate::i18n::tr("Кадр"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            geom,
            straighten,
            iced::widget::scrollable(aspects).direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(3).scroller_width(3)
            )),
            button(text(crate::i18n::tr("✨ Умный кроп")))
                .style(theme::secondary)
                .on_press_maybe((!self.busy).then_some(wrap(Msg::Smart))),
        ]
        .spacing(10);

        let mut light = column![row![
            text(crate::i18n::tr("Свет и цвет"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            space::horizontal(),
            button(text(crate::i18n::tr("Авто")).size(crate::theme::SMALL))
                .style(theme::chip)
                .on_press_maybe((!self.busy).then_some(wrap(Msg::Auto))),
            button(text(crate::i18n::tr("сброс")).size(crate::theme::SMALL))
                .style(theme::chip)
                .on_press(wrap(Msg::ResetAdj)),
        ]
        .spacing(6)
        .align_y(Alignment::Center)]
        .spacing(8);
        for (i, (key, lo, hi, label, _)) in ADJ_RANGES.iter().enumerate() {
            let step = if *key == "exposure" { 0.05 } else { 1.0 };
            let v = self.adj[i];
            let shown = if *key == "exposure" {
                format!("{}{:.2}", if v > 0.0 { "+" } else { "" }, v)
            } else {
                format!("{}{}", if v > 0.0 { "+" } else { "" }, v.round())
            };
            light = light.push(
                row![
                    text(crate::i18n::tr(label)).width(110),
                    mouse_area(slider(*lo..=*hi, v, move |x| wrap(Msg::Slider(i, x))).step(step))
                        .on_double_click(wrap(Msg::ResetSlider(i))),
                    text(shown).width(52)
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let size = column![
            text(crate::i18n::tr("Размер"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            text_input(
                crate::i18n::tr("Длинная сторона, px (без изменений)"),
                &self.max_side
            )
            .style(crate::theme::input)
            .on_input(|s| wrap(Msg::MaxSide(s)))
        ]
        .spacing(8);

        let base = self.recipe_parent.unwrap_or(shown);
        let recipe = column![
            text(crate::i18n::choose("Рецепт JSON", "JSON recipe"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            text_editor(&self.recipe)
                .style(theme::editor)
                .height(180)
                .placeholder(r#"{"ops":[{"op":"auto_normalize"}]}"#)
                .on_action(|a| wrap(Msg::EditRecipe(a))),
            text(crate::i18n::choose(
                "Только рецепт, без ползунков. Предыдущая версия сохранится.",
                "Renders the recipe alone and keeps the previous version."
            ))
            .size(crate::theme::SMALL)
            .style(muted),
            button(text(crate::trf!(
                "Рецепт из v{base} → v{next}",
                "Render v{base} → v{next}"
            )))
            .style(theme::secondary)
            .on_press_maybe(
                (!busy
                    && !self.busy
                    && self.base.is_some()
                    && !self.recipe.text().trim().is_empty())
                .then_some(wrap(Msg::RenderRecipe))
            ),
        ]
        .spacing(8);

        let ops = self.ops();
        let out = geometry::output_size(self.source.0, self.source.1, &ops);
        let footer = column![
            text(format!(
                "v{shown} {}×{} → {}×{}",
                self.source.0, self.source.1, out.0, out.1
            ))
            .size(12.0)
            .style(muted),
            row![
                button(text(crate::i18n::tr("Сбросить всё")))
                    .style(theme::secondary)
                    .on_press(wrap(Msg::ResetAll)),
                space::horizontal(),
                super::busy_tip(
                    button(text(crate::trf!("Применить → v{next}", "Apply → v{next}")))
                        .style(theme::primary)
                        .on_press_maybe(
                            (!busy && !self.busy && self.base.is_some())
                                .then_some(wrap(Msg::Apply))
                        ),
                    busy
                )
            ],
            text(crate::i18n::tr(
                "Локально, без Codex. Результат — новая версия в дереве."
            ))
            .size(crate::theme::SMALL)
            .style(muted),
        ]
        .spacing(8);
        column![
            scrollable(
                column![frame_section, light, size, recipe]
                    .spacing(20)
                    .padding([0, 8])
            )
            .height(Length::Fill),
            footer
        ]
        .spacing(10)
        .into()
    }
}

/// Crop frame over the preview: drag inside to move, edges and corners to resize.
struct CropCanvas {
    width: f32,
    height: f32,
    frame: Frame,
    aspect: Option<f64>,
}

#[derive(Default)]
struct DragState {
    active: Option<(Grip, Point, Frame)>,
}

const HANDLE: f32 = 12.0;

impl CropCanvas {
    /// Image rectangle inside the canvas bounds and the image-pixel → screen scale.
    fn placement(&self, bounds: Size) -> (Rectangle, f32) {
        let (x, y, k) = contain(bounds.width, bounds.height, self.width, self.height);
        (
            Rectangle::new(Point::new(x, y), Size::new(self.width * k, self.height * k)),
            k,
        )
    }

    fn frame_rect(&self, img: Rectangle) -> Rectangle {
        Rectangle {
            x: img.x + self.frame.x as f32 * img.width,
            y: img.y + self.frame.y as f32 * img.height,
            width: self.frame.w as f32 * img.width,
            height: self.frame.h as f32 * img.height,
        }
    }

    fn grip_at(&self, r: Rectangle, p: Point) -> Option<Grip> {
        let near = |a: f32, b: f32| (a - b).abs() <= HANDLE;
        let (l, t, rr, b) = (r.x, r.y, r.x + r.width, r.y + r.height);
        let inside_x = p.x > l - HANDLE && p.x < rr + HANDLE;
        let inside_y = p.y > t - HANDLE && p.y < b + HANDLE;
        let g = match (near(p.x, l), near(p.x, rr), near(p.y, t), near(p.y, b)) {
            (true, _, true, _) => Grip::NW,
            (_, true, true, _) => Grip::NE,
            (true, _, _, true) => Grip::SW,
            (_, true, _, true) => Grip::SE,
            (true, ..) if inside_y => Grip::W,
            (_, true, ..) if inside_y => Grip::E,
            (_, _, true, _) if inside_x => Grip::N,
            (_, _, _, true) if inside_x => Grip::S,
            _ if r.contains(p) => Grip::Move,
            _ => return None,
        };
        Some(g)
    }
}

impl canvas::Program<Message> for CropCanvas {
    type State = DragState;

    fn update(
        &self,
        state: &mut DragState,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let (img, k) = self.placement(bounds.size());
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                let grip = self.grip_at(self.frame_rect(img), p)?;
                state.active = Some((grip, p, self.frame));
                Some(canvas::Action::capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let (grip, start, frame) = state.active?;
                let p = cursor.position_from(bounds.position())?;
                let (dx, dy) = (
                    f64::from((p.x - start.x) / k),
                    f64::from((p.y - start.y) / k),
                );
                let f = drag(
                    frame,
                    grip,
                    dx,
                    dy,
                    f64::from(self.width),
                    f64::from(self.height),
                    self.aspect,
                );
                Some(canvas::Action::publish(wrap(Msg::Frame(f))).and_capture())
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.active.take()?;
                Some(canvas::Action::capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &DragState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = CanvasFrame::new(renderer, bounds.size());
        let (img, _) = self.placement(bounds.size());
        let r = self.frame_rect(img);
        let shade = Color {
            a: 0.55,
            ..Color::BLACK
        };
        // Darken outside the frame.
        frame.fill_rectangle(img.position(), Size::new(img.width, r.y - img.y), shade);
        frame.fill_rectangle(
            Point::new(img.x, r.y + r.height),
            Size::new(img.width, img.y + img.height - r.y - r.height),
            shade,
        );
        frame.fill_rectangle(
            Point::new(img.x, r.y),
            Size::new(r.x - img.x, r.height),
            shade,
        );
        frame.fill_rectangle(
            Point::new(r.x + r.width, r.y),
            Size::new(img.x + img.width - r.x - r.width, r.height),
            shade,
        );
        // Thirds.
        let thin = Stroke::default().with_width(1.0).with_color(Color {
            a: 0.45,
            ..Color::WHITE
        });
        for i in 1..3 {
            let fx = r.x + r.width * i as f32 / 3.0;
            let fy = r.y + r.height * i as f32 / 3.0;
            frame.stroke(
                &Path::line(Point::new(fx, r.y), Point::new(fx, r.y + r.height)),
                thin,
            );
            frame.stroke(
                &Path::line(Point::new(r.x, fy), Point::new(r.x + r.width, fy)),
                thin,
            );
        }
        frame.stroke(
            &Path::rectangle(r.position(), r.size()),
            Stroke::default().with_width(1.5).with_color(Color::WHITE),
        );
        for (x, y) in [
            (r.x, r.y),
            (r.x + r.width, r.y),
            (r.x, r.y + r.height),
            (r.x + r.width, r.y + r.height),
            (r.x + r.width / 2.0, r.y),
            (r.x + r.width / 2.0, r.y + r.height),
            (r.x, r.y + r.height / 2.0),
            (r.x + r.width, r.y + r.height / 2.0),
        ] {
            frame.fill_rectangle(
                Point::new(x - 4.0, y - 4.0),
                Size::new(8.0, 8.0),
                theme::ACCENT,
            );
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &DragState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.active.is_some() {
            return mouse::Interaction::Grabbing;
        }
        let Some(p) = cursor.position_in(bounds) else {
            return mouse::Interaction::default();
        };
        let (img, _) = self.placement(bounds.size());
        match self.grip_at(self.frame_rect(img), p) {
            Some(Grip::Move) => mouse::Interaction::Grab,
            Some(Grip::N | Grip::S) => mouse::Interaction::ResizingVertically,
            Some(Grip::E | Grip::W) => mouse::Interaction::ResizingHorizontally,
            Some(Grip::NE | Grip::SW) => mouse::Interaction::ResizingDiagonallyUp,
            Some(Grip::NW | Grip::SE) => mouse::Interaction::ResizingDiagonallyDown,
            None => mouse::Interaction::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx, PID};

    fn ready(ctx: &Ctx) -> Tools {
        let mut t = Tools::default();
        let _ = t.open(ctx, PID, 3);
        let base = lumo::service::preview_base(&ctx.app, PID, 3).unwrap();
        let size = (base.width(), base.height());
        let _ = t.update(
            ctx,
            PID,
            3,
            4,
            Msg::Base(Ok(Base {
                key: (PID.into(), 3),
                image: Arc::new(base),
                size,
                recipe: None,
            })),
        );
        t
    }

    #[test]
    fn only_the_newest_slider_value_renders_while_busy() {
        let (_t, ctx) = fake_ctx();
        let mut t = ready(&ctx);
        assert_eq!(t.renders, 1);
        for v in 1..=10 {
            let _ = t.update(&ctx, PID, 3, 4, Msg::Slider(1, f64::from(v)));
        }
        assert_eq!(t.renders, 1, "one render at a time");
        assert!(t.stale);
        let p = lumo::service::preview_rgba(&ctx.app, PID, 3, &Adj::default()).unwrap();
        let pic = Picture {
            handle: crate::cache::rgba_handle(&DynamicImage::ImageRgba8(p.clone())),
            width: p.width(),
            height: p.height(),
        };
        let _ = t.update(
            &ctx,
            PID,
            3,
            4,
            Msg::Rendered((PID.into(), 2), 1, Ok(pic.clone())),
        );
        assert!(t.preview.is_none(), "late preview from v2");
        assert!(t.rendering);
        let _ = t.update(&ctx, PID, 3, 4, Msg::Rendered((PID.into(), 3), 1, Ok(pic)));
        assert_eq!(t.renders, 2, "then exactly one more, with the last value");
        assert_eq!(t.adj[1], 10.0);
    }

    #[test]
    #[ignore = "release performance: 1600 px adjustment preview under 100 ms"]
    fn slider_preview_under_one_hundred_ms() {
        let base = DynamicImage::ImageRgb8(::image::RgbImage::from_fn(1600, 1067, |x, y| {
            ::image::Rgb([(x / 8) as u8, (y / 8) as u8, ((x + y) / 16) as u8])
        }));
        let ops =
            parse_ops(&json!({"adj": {"exposure": 0.4, "contrast": 12.0, "saturation": 8.0}}))
                .unwrap();
        let start = std::time::Instant::now();
        let picture = render_preview(&base, &ops, &ops.adj);
        let elapsed = start.elapsed();
        assert_eq!((picture.width, picture.height), (1600, 1067));
        assert!(
            elapsed < std::time::Duration::from_millis(100),
            "{elapsed:?}"
        );
    }

    #[test]
    fn ops_match_the_web_form_and_apply_like_the_cli() {
        let (_t, ctx) = fake_ctx();
        let mut t = ready(&ctx);
        let _ = t.update(&ctx, PID, 3, 4, Msg::RotRight);
        let _ = t.update(&ctx, PID, 3, 4, Msg::Aspect(Aspect::Ratio(1, 1)));
        let _ = t.update(&ctx, PID, 3, 4, Msg::Slider(0, 0.5));
        t.max_side = "64".into();
        let ops = t.ops();
        assert_eq!(ops.rotate, 90.0);
        assert_eq!(ops.crop.unwrap().aspect, Some(1.0));
        assert_eq!(ops.max_side, Some(64));
        assert_eq!(ops.adj.get("exposure"), 0.5);
        let meta = lumo::service::apply_tools(&ctx.app, PID, 3, &ops).unwrap();
        let v = lumo_core::store::current_version(&meta).unwrap();
        assert!(v.prompt.as_deref().unwrap().starts_with("Ручная правка"));
    }

    #[test]
    fn auto_sets_sliders_like_the_service() {
        let (_t, ctx) = fake_ctx();
        let mut t = ready(&ctx);
        let adj = lumo::service::auto_adj(&ctx.app, PID, 3).unwrap();
        let _ = t.update(&ctx, PID, 3, 4, Msg::AutoDone(Ok(adj.clone())));
        for (i, (key, ..)) in ADJ_RANGES.iter().enumerate() {
            assert_eq!(t.adj[i], adj.get(key), "{key}");
        }
    }

    #[test]
    fn straighten_keeps_frame_inside() {
        let (_t, ctx) = fake_ctx();
        let mut t = ready(&ctx);
        let _ = t.update(&ctx, PID, 3, 4, Msg::Straighten(12.34));
        assert_eq!(t.straighten, 12.3);
        let f = t.frame.unwrap();
        assert!(f.x > 0.0 && f.y > 0.0 && f.w < 1.0 && f.h < 1.0);
    }
}
