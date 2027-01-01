//! crate::i18n::tr("✂ Инструменты"): crop frame, rotation, light and colour, size (requirement R7, design §6.4).

mod controls;

use std::sync::Arc;

use ::image::DynamicImage;
use iced::keyboard::{key::Named, Modifiers};
use iced::mouse;
use iced::widget::canvas::{self, Frame as CanvasFrame, Geometry, Path, Stroke};
use iced::widget::{
    button, canvas as canvas_widget, column, container, image, row, scrollable, space, stack, text,
    text_editor, text_input, Row,
};
use iced::{
    Alignment, Color, ContentFit, Element, Length, Point, Rectangle, Renderer, Size, Task, Theme,
};
use lumo_core::meta::PhotoMeta;
use lumo_imaging::ops::{parse_ops, Adj, Crop, Ops, ADJ_RANGES};
use serde_json::{json, Map, Value};

use super::{export::focus, Msg as PhotoMsg};
use crate::app::Message;
use crate::cache::{rgba_handle, Picture};
use crate::ctx::{blocking, Ctx, Res};
use crate::geometry::{self, contain, drag, frame_to_crop, full_frame, Frame, Grip};
use crate::i18n::{choose, tr};
use crate::screens::gallery::muted;
use crate::theme;
use controls::{action, adjustment};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Aspect {
    Free,
    Original,
    Ratio(u32, u32),
}

pub const ASPECTS: [(Aspect, &str); 8] = [
    (Aspect::Free, "Свободно"),
    (Aspect::Original, "Оригинал"),
    (Aspect::Ratio(1, 1), "1:1"),
    (Aspect::Ratio(4, 5), "4:5"),
    (Aspect::Ratio(3, 2), "3:2"),
    (Aspect::Ratio(2, 3), "2:3"),
    (Aspect::Ratio(16, 9), "16:9"),
    (Aspect::Ratio(9, 16), "9:16"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Group {
    #[default]
    Crop,
    Light,
    Advanced,
    Closed,
}

#[derive(Debug, Clone)]
pub struct Base {
    key: (String, u32),
    image: Arc<DynamicImage>,
    size: (u32, u32),
    recipe: Option<(u32, String)>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Toggle(Group),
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
    group: Group,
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
    pub(super) preview: Option<Picture>,
    /// Render requests: the newest generation wins; one render runs at a time.
    generation: u64,
    rendering: bool,
    pub stale: bool,
    pub renders: u64,
    pub(super) busy: bool,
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
            Msg::Toggle(group) => {
                self.group = if self.group == group {
                    Group::Closed
                } else {
                    group
                };
                Task::none()
            }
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

    pub fn stage(&self, zoom: f32) -> Element<'_, Message> {
        let Some(p) = &self.preview else {
            return container(text(crate::i18n::tr("Готовлю превью…")).style(muted))
                .center(Length::Fill)
                .into();
        };
        let picture = container(
            image(p.handle.clone())
                .scale(zoom)
                .content_fit(ContentFit::Contain)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .padding(INSET);
        if self.group != Group::Crop {
            return picture.into();
        }
        let crop = CropCanvas {
            zoom,
            width: p.width as f32,
            height: p.height as f32,
            frame: self.frame.unwrap_or(Frame::FULL),
            aspect: self.aspect_value(),
        };
        focus::input(
            "crop-frame",
            stack![
                picture,
                canvas_widget(crop).width(Length::Fill).height(Length::Fill)
            ],
            None,
            move |key, modifiers| crop.key(key, modifiers),
        )
    }

    fn crop_controls(&self) -> Element<'_, Message> {
        let mut ratios = column![].spacing(8);
        for choices in ASPECTS.chunks(4) {
            let mut line = Row::new().spacing(8);
            for &(aspect, label) in choices {
                // Leave more room for the localized names in the first row.
                let weight = if matches!(aspect, Aspect::Free | Aspect::Original) {
                    5
                } else {
                    3
                };
                line = line.push(focus::button(
                    label,
                    wrap(Msg::Aspect(aspect)),
                    button(text(tr(label)).center().width(Length::Fill))
                        .padding([7, 2])
                        .width(Length::FillPortion(weight))
                        .style(theme::chosen(self.aspect.unwrap_or(Aspect::Free) == aspect)),
                ));
            }
            ratios = ratios.push(line);
        }
        let transform = |label, msg| {
            focus::button(
                label,
                wrap(msg),
                button(text(label).center().width(Length::Fill))
                    .width(Length::Fill)
                    .padding([6, 2])
                    .style(theme::secondary),
            )
        };
        column![
            ratios,
            row![
                transform("⟲ 90°", Msg::RotLeft),
                transform("⟳ 90°", Msg::RotRight),
                transform("⇋", Msg::FlipH),
                transform("⇅", Msg::FlipV),
            ]
            .spacing(8),
            adjustment(
                "Горизонт",
                -45.0..=45.0,
                self.straighten,
                0.1,
                format!("{:.1}°", self.straighten),
                Msg::Straighten
            ),
            row![
                action("smart-crop", tr("✨ Умный кроп"), Msg::Smart, !self.busy),
                space::horizontal(),
                action(
                    "reset-crop",
                    choose("Сброс кадра", "Reset Crop"),
                    Msg::ResetGeom,
                    true
                ),
            ],
            row![
                text(tr("Длинная сторона")),
                text_input(tr("как есть"), &self.max_side)
                    .style(theme::input)
                    .on_input(|s| wrap(Msg::MaxSide(s))),
                text(choose("пкс", "px")).style(muted),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            text(choose(
                "На рамке: стрелки — сдвиг, Shift + стрелки — размер.",
                "On the frame, use arrows to move and Shift + arrows to resize."
            ))
            .size(theme::SMALL)
            .style(muted),
        ]
        .spacing(12)
        .into()
    }

    fn light_controls(&self) -> Element<'_, Message> {
        let mut light = column![].spacing(10);
        for (i, &(key, lo, hi, label, _)) in ADJ_RANGES.iter().enumerate() {
            let exposure = key == "exposure";
            let step = if exposure { 0.05 } else { 1.0 };
            let v = self.adj[i];
            let precision = if exposure { 2 } else { 0 };
            let shown = if v == 0.0 {
                format!("{v:.precision$}")
            } else {
                format!("{v:+.precision$}")
            };
            light = light.push(adjustment(label, lo..=hi, v, step, shown, move |v| {
                Msg::Slider(i, v)
            }));
        }
        light
            .push(row![
                action("auto-light", tr("Авто"), Msg::Auto, !self.busy),
                space::horizontal(),
                action(
                    "reset-light",
                    choose("Сбросить свет и цвет", "Reset Light & Color"),
                    Msg::ResetAdj,
                    true
                ),
            ])
            .into()
    }

    fn advanced(&self, shown: u32, next: u32, busy: bool) -> Element<'_, Message> {
        let base = self.recipe_parent.unwrap_or(shown);
        column![
            text(choose("Рецепт JSON", "JSON recipe")).font(theme::STRONG),
            text_editor(&self.recipe)
                .style(theme::editor)
                .height(158)
                .placeholder(r#"{"ops":[{"op":"auto_normalize"}]}"#)
                .on_action(|a| wrap(Msg::EditRecipe(a))),
            text(choose(
                "Только рецепт, без ползунков. Предыдущая версия сохранится.",
                "Renders the recipe alone and keeps the previous version."
            ))
            .size(theme::SMALL)
            .style(muted),
            action(
                "render-recipe",
                crate::trf!("Рецепт из v{base} → v{next}", "Render v{base} → v{next}"),
                Msg::RenderRecipe,
                !busy && !self.busy && self.base.is_some() && !self.recipe.text().trim().is_empty()
            ),
        ]
        .spacing(10)
        .into()
    }

    fn section<'a>(
        &'a self,
        group: Group,
        id: &'static str,
        label: &'static str,
        body: impl FnOnce() -> Element<'a, Message>,
    ) -> Element<'a, Message> {
        let open = self.group == group;
        let header = focus::button(
            id,
            wrap(Msg::Toggle(group)),
            button(
                row![
                    text(label).font(theme::STRONG).size(theme::HEADING),
                    space::horizontal(),
                    text(if open { "−" } else { "+" }).size(theme::HEADING)
                ]
                .align_y(Alignment::Center),
            )
            .padding([7, 10])
            .width(Length::Fill)
            .style(theme::secondary),
        );
        // Keep each heading in the same widget tree slot as its body changes.
        column![header, open.then(body)].spacing(12).into()
    }

    pub fn pane(&self, shown: u32, next: u32, busy: bool, floating: bool) -> Element<'_, Message> {
        let sections = column![
            self.section(Group::Crop, "crop", tr("Кадр"), || self.crop_controls()),
            self.section(Group::Light, "light", tr("Свет и цвет"), || self
                .light_controls()),
            self.section(
                Group::Advanced,
                "advanced",
                choose("Дополнительно", "Advanced"),
                || self.advanced(shown, next, busy)
            ),
        ]
        .spacing(10)
        .padding(5);
        let out = geometry::output_size(self.source.0, self.source.1, &self.ops());
        let create =
            button(text(crate::trf!("Создать v{next}", "Create v{next}"))).style(theme::primary);
        let create = if busy || self.busy || self.base.is_none() {
            super::busy_tip(create, busy)
        } else {
            focus::button("create-version", wrap(Msg::Apply), create)
        };
        let footer = column![
            text(format!(
                "v{shown}   {}×{} → {}×{}",
                self.source.0, self.source.1, out.0, out.1
            ))
            .style(muted),
            row![
                action("reset-tools", tr("Сбросить всё"), Msg::ResetAll, true),
                space::horizontal(),
                create,
            ],
        ]
        .spacing(10)
        .padding(5);
        let scroll = scrollable(sections).height(Length::Fill);
        let scroll: Element<'_, Message> = if floating {
            focus::reveal_focus(scroll.spacing(4).into())
        } else {
            scroll.into()
        };
        column![scroll, footer].spacing(8).into()
    }
}

/// Crop frame over the preview: drag inside to move, edges and corners to resize.
#[derive(Clone, Copy)]
struct CropCanvas {
    zoom: f32,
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
// Keep the full 8 px handles visible even when the frame fills the photo.
const INSET: f32 = 5.0;

pub(super) fn placement(bounds: Size, width: f32, height: f32, zoom: f32) -> (Rectangle, f32) {
    let (_, _, fit) = contain(
        bounds.width - 2. * INSET,
        bounds.height - 2. * INSET,
        width,
        height,
    );
    let scale = fit * zoom;
    let size = Size::new(width * scale, height * scale);
    (
        Rectangle::new(
            Point::new(
                (bounds.width - size.width) / 2.,
                (bounds.height - size.height) / 2.,
            ),
            size,
        ),
        scale,
    )
}

impl CropCanvas {
    fn key(&self, key: Named, modifiers: Modifiers) -> Option<Message> {
        if !(modifiers.is_empty() || modifiers == Modifiers::SHIFT) {
            return None;
        }
        let (dx, dy, edge) = match key {
            Named::ArrowLeft => (-1., 0., Grip::E),
            Named::ArrowRight => (1., 0., Grip::E),
            Named::ArrowUp => (0., -1., Grip::S),
            Named::ArrowDown => (0., 1., Grip::S),
            _ => return None,
        };
        let grip = if modifiers.shift() { edge } else { Grip::Move };
        Some(wrap(Msg::Frame(drag(
            self.frame,
            grip,
            dx,
            dy,
            self.width.into(),
            self.height.into(),
            self.aspect,
        ))))
    }

    /// Image rectangle inside the canvas bounds and the image-pixel → screen scale.
    fn placement(&self, bounds: Size) -> (Rectangle, f32) {
        placement(bounds, self.width, self.height, self.zoom)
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

    #[tokio::test]
    async fn compact_ratio_buttons_are_two_visible_rows_and_select_their_aspect() {
        use iced::advanced::{
            clipboard,
            renderer::Headless,
            widget::{operation::focusable, Id, Operation},
        };
        use iced::Event;
        use iced_runtime::{user_interface, UserInterface};

        #[derive(Default)]
        struct Ratios(Vec<Rectangle>);

        impl Operation for Ratios {
            fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
                visit(self);
            }

            fn focusable(
                &mut self,
                id: Option<&Id>,
                bounds: Rectangle,
                _: &mut dyn focusable::Focusable,
            ) {
                if ASPECTS.iter().any(|(_, label)| id == Some(&Id::new(label))) {
                    self.0.push(bounds);
                }
            }
        }

        let (_temp, ctx) = fake_ctx();
        let t = ready(&ctx);
        let mut renderer =
            Renderer::new(iced::Font::default(), theme::TEXT.into(), Some("tiny-skia"))
                .await
                .unwrap();
        // Minimum window, inside the inspector padding and below the tabs.
        let size = Size::new(284., 503.);
        let mut ui = UserInterface::build(
            t.pane(3, 4, false, false),
            size,
            user_interface::Cache::new(),
            &mut renderer,
        );
        let mut ratios = Ratios::default();
        ui.operate(&renderer, &mut ratios);
        assert_eq!(ratios.0.len(), ASPECTS.len());
        assert!(ratios.0[4].y > ratios.0[0].y);
        for (i, (aspect, _)) in ASPECTS.into_iter().enumerate() {
            let bounds = ratios.0[i];
            assert_eq!(bounds.y, ratios.0[i / 4 * 4].y);
            assert!(bounds.x >= 0. && bounds.x + bounds.width <= size.width);
            assert!(bounds.y >= 0. && bounds.y + bounds.height <= size.height);
            let mut messages = vec![];
            ui.update(
                &[
                    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                ],
                mouse::Cursor::Available(bounds.center()),
                &mut renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            assert!(matches!(messages.as_slice(),
                [Message::Photo(PhotoMsg::Tools(Msg::Aspect(selected)))] if *selected == aspect
            ));
        }
    }

    #[tokio::test]
    async fn portrait_and_exposure_survive_group_changes_and_save_together() {
        use iced::futures::StreamExt;
        use iced_runtime::{task, Action};

        let (_temp, ctx) = fake_ctx();
        let mut t = ready(&ctx);
        let _ = t.update(&ctx, PID, 3, 4, Msg::Aspect(Aspect::Ratio(9, 16)));
        let mut frame = t.frame.unwrap();
        frame.x = 0.25;
        for msg in [
            Msg::Frame(frame),
            Msg::Toggle(Group::Light),
            Msg::Slider(0, 0.5),
            Msg::Toggle(Group::Advanced),
            Msg::Toggle(Group::Crop),
        ] {
            let _ = t.update(&ctx, PID, 3, 4, msg);
        }
        assert_eq!(t.group, Group::Crop);
        assert_eq!(t.frame, Some(frame));
        let ops = t.ops();
        assert_eq!(ops.crop.unwrap().aspect, Some(9. / 16.));
        assert_eq!(ops.adj.get("exposure"), 0.5);
        let root = &ctx.app.root;
        let before = root.load_meta(PID).unwrap();
        let save = t.update(&ctx, PID, 3, 4, Msg::Apply);
        let mut actions = task::into_stream(save).unwrap();
        let Some(Action::Output(Message::Photo(PhotoMsg::Tools(Msg::Applied(Ok(meta)))))) =
            actions.next().await
        else {
            panic!("expected the new manual version");
        };
        assert_eq!(root.load_meta(PID).unwrap(), meta);
        assert_eq!(meta.current, 4);
        assert_eq!(meta.versions[..4], before.versions);
        let version = lumo_core::store::current_version(&meta).unwrap();
        assert_eq!(version.parent, Some(3));
        assert_eq!(version.extra["ops"], ops.to_json());
        let saved = root.version_image(PID, &version.file).unwrap();
        assert_eq!((saved.width(), saved.height()), (27, 48));
        let base = root.version_image(PID, "v3.png").unwrap();
        let crop = base.crop_imm(16, 0, 27, 48);
        let expected = lumo_imaging::adjust::adjust_image(crop.clone(), &ops.adj);
        assert!(saved.to_rgba8() == expected.to_rgba8());
        assert!(saved.to_rgba8() != crop.to_rgba8());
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
