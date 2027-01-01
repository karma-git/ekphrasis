//! crate::i18n::tr("🧽 Стереть и фон"): mask brush, people, fill, background (requirement R9, design §6.6).

use std::collections::BTreeSet;

use ::image::{GrayImage, Luma, RgbaImage};
use iced::futures::{SinkExt, Stream};
use iced::mouse;
use iced::widget::canvas::{self, Frame as CanvasFrame, Geometry, Path, Stroke};
use iced::widget::image::Handle;
use iced::widget::{
    button, canvas as canvas_widget, column, container, image, progress_bar, radio, row,
    scrollable, slider, space, stack, text, text_input, Row,
};
use iced::{
    Alignment, Color, ContentFit, Element, Length, Point, Rectangle, Renderer, Task, Theme,
};
use lumo_masks::operations::{BackgroundSpec, EraseSpec};
use lumo_masks::segment::Component;

use super::Msg as PhotoMsg;
use crate::app::Message;
use crate::cache::{rgba_handle, Picture};
use crate::ctx::{blocking, Ctx, Res};
use crate::geometry::{contain, mask_is_empty, stroke};
use crate::screens::gallery::muted;
use crate::theme;

const UNDO_DEPTH: usize = 20;
const MASK_RGB: [u8; 3] = [255, 40, 90];
const PERSON_RGB: [u8; 3] = [60, 140, 255];
const OVERLAY_ALPHA: u8 = 140;
pub const BG_COLORS: [&str; 6] = [
    "#ffffff", "#000000", "#f2f2f2", "#1e1e22", "#7c5cff", "#3ccf7a",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Brush,
    Eraser,
    Pick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Lama,
    Codex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bg {
    Transparent,
    Color,
    Blur,
}

#[derive(Debug, Clone)]
pub struct People {
    pub labels: GrayImage,
    pub people: Vec<Component>,
}

#[derive(Debug, Clone)]
pub enum Progress {
    Line(String),
    Found(Res<People>),
    Warmed(Res<()>),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Base((String, u32), Res<Picture>),
    Tool(Tool),
    Brush(f32),
    Down(f32, f32, f32),
    Move(f32, f32, f32),
    Up,
    Undo,
    Clear,
    FindPeople,
    Progress(Progress),
    Engine(Engine),
    Hint(String),
    Erase,
    Started(Res<()>),
    Bg(Bg),
    Color(String),
    #[cfg(target_os = "macos")]
    PickColor,
    Blur(u32),
    Background,
}

fn wrap(m: Msg) -> Message {
    Message::Photo(PhotoMsg::Erase(m))
}

pub struct Erase {
    key: Option<(String, u32)>,
    base: Option<Picture>,
    pub mask: Option<GrayImage>,
    undo: Vec<(GrayImage, BTreeSet<u8>)>,
    pub tool: Tool,
    brush: f32,
    last: Option<(f32, f32)>,
    labels: Option<GrayImage>,
    pub people: Vec<Component>,
    pub selected: BTreeSet<u8>,
    overlay: Option<Handle>,
    info: String,
    progress: Option<f32>,
    engine: Engine,
    hint: String,
    bg: Bg,
    color: String,
    blur: u32,
    working: bool,
    /// Set when a job starts; the photo screen switches to the Codex tab to show it.
    pub started: bool,
}

impl Default for Erase {
    fn default() -> Self {
        Self {
            key: None,
            base: None,
            mask: None,
            undo: vec![],
            tool: Tool::Brush,
            brush: 36.0,
            last: None,
            labels: None,
            people: vec![],
            selected: BTreeSet::new(),
            overlay: None,
            info: String::new(),
            progress: None,
            engine: Engine::Lama,
            hint: String::new(),
            bg: Bg::Transparent,
            color: "#ffffff".into(),
            blur: 45,
            working: false,
            started: false,
        }
    }
}

/// crate::i18n::tr("  isnet.onnx: 40% из 170 МБ") → 0.4.
pub fn percent(line: &str) -> Option<f32> {
    let end = line.find('%')?;
    let start = line[..end]
        .rfind(|c: char| !c.is_ascii_digit())
        .map_or(0, |i| i + 1);
    line[start..end]
        .parse::<f32>()
        .ok()
        .map(|p| (p / 100.0).clamp(0.0, 1.0))
}

/// Unselected people remain protected, including against dilation and manual strokes.
pub fn keep_mask(
    labels: &GrayImage,
    people: &[Component],
    selected: &BTreeSet<u8>,
) -> Option<GrayImage> {
    let kept: BTreeSet<u8> = people
        .iter()
        .map(|p| p.id)
        .filter(|id| !selected.contains(id))
        .collect();
    if kept.is_empty() {
        return None;
    }
    Some(GrayImage::from_fn(
        labels.width(),
        labels.height(),
        |x, y| {
            let id = labels.get_pixel(x, y).0[0];
            let on = id != 0 && kept.contains(&id);
            Luma([if on { 255 } else { 0 }])
        },
    ))
}

/// Add (on) or remove (off) a person's pixels from the mask.
pub fn toggle_person(mask: &mut GrayImage, labels: &GrayImage, id: u8, on: bool) {
    for (m, l) in mask.pixels_mut().zip(labels.pixels()) {
        if l.0[0] == id {
            m.0[0] = if on { 255 } else { 0 };
        }
    }
}

fn png(mask: &GrayImage) -> lumo_core::Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    mask.write_to(&mut out, ::image::ImageFormat::Png)
        .map_err(|e| lumo_core::Error::Image(e.to_string()))?;
    Ok(out.into_inner())
}

fn people_stream(app: lumo::app::App, pid: String, n: u32) -> impl Stream<Item = Progress> {
    iced::stream::channel(32, async move |mut out| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let work = tokio::task::spawn_blocking(move || {
            let log = |line: &str| {
                let _ = tx.send(line.to_owned());
            };
            lumo::service::people_logged(&app, &pid, n, Some(&log))
        });
        while let Some(line) = rx.recv().await {
            let _ = out.send(Progress::Line(line)).await;
        }
        let result = match work.await {
            Ok(r) => r.map_err(crate::ctx::text).map(|p| People {
                labels: p.labels,
                people: p.people,
            }),
            Err(e) => Err(e.to_string()),
        };
        let _ = out.send(Progress::Found(result)).await;
    })
}

impl Erase {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn open(&mut self, ctx: &Ctx, pid: &str, n: u32) -> Task<Message> {
        if self.key.as_ref() == Some(&(pid.to_owned(), n)) {
            return Task::none();
        }
        self.reset();
        let key = (pid.to_owned(), n);
        self.key = Some(key.clone());
        let (app, pid2) = (ctx.app.clone(), pid.to_owned());
        let base = Task::perform(
            blocking(move || {
                let im = lumo::service::preview_base(&app, &pid2, n)?;
                Ok(Picture {
                    handle: rgba_handle(&im),
                    width: im.width(),
                    height: im.height(),
                })
            }),
            move |r| wrap(Msg::Base(key, r)),
        );
        // Preload models while the user paints.
        let seg = ctx.app.segmenter.clone();
        let warm = Task::perform(blocking(move || seg.warm()), |r| {
            wrap(Msg::Progress(Progress::Warmed(r)))
        });
        Task::batch([base, warm])
    }

    fn push_undo(&mut self) {
        if let Some(m) = &self.mask {
            self.undo.push((m.clone(), self.selected.clone()));
            if self.undo.len() > UNDO_DEPTH {
                self.undo.remove(0);
            }
        }
    }

    fn rebuild_overlay(&mut self) {
        let Some(mask) = &self.mask else {
            return;
        };
        let mut rgba = RgbaImage::new(mask.width(), mask.height());
        for (i, px) in rgba.pixels_mut().enumerate() {
            let (x, y) = (i as u32 % mask.width(), i as u32 / mask.width());
            if mask.get_pixel(x, y).0[0] > 0 {
                *px = ::image::Rgba([MASK_RGB[0], MASK_RGB[1], MASK_RGB[2], OVERLAY_ALPHA]);
            } else if let Some(l) = &self.labels {
                let id = l.get_pixel(x, y).0[0];
                if id != 0 && !self.selected.contains(&id) {
                    *px =
                        ::image::Rgba([PERSON_RGB[0], PERSON_RGB[1], PERSON_RGB[2], OVERLAY_ALPHA]);
                }
            }
        }
        self.overlay = Some(Handle::from_rgba(
            rgba.width(),
            rgba.height(),
            rgba.into_raw(),
        ));
    }

    fn people_info(&self) -> String {
        if self.people.is_empty() {
            return String::new();
        }
        crate::trf!("Найдено: {}. Выделено: {}. Синие — не выделены; режим «👆 Люди»: клик выделяет или снимает.", "Found: {}. Selected: {}. Blue means unselected; click in People mode to toggle.",
            self.people.len(),
            self.selected.len()
        )
    }

    pub fn update(&mut self, ctx: &Ctx, pid: &str, n: u32, _next: u32, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Base(key, _) if self.key.as_ref() != Some(&key) => Task::none(),
            Msg::Base(_, Ok(p)) => {
                self.mask = Some(GrayImage::new(p.width, p.height));
                self.base = Some(p);
                self.rebuild_overlay();
                Task::none()
            }
            Msg::Base(_, Err(e)) => Task::done(Message::error(e)),
            Msg::Tool(t) => {
                self.tool = t;
                Task::none()
            }
            Msg::Brush(b) => {
                self.brush = b;
                Task::none()
            }
            Msg::Down(x, y, k) => {
                if self.tool == Tool::Pick {
                    self.pick(x, y);
                    return Task::none();
                }
                self.push_undo();
                self.last = Some((x, y));
                self.paint((x, y), (x, y), k);
                Task::none()
            }
            Msg::Move(x, y, k) => {
                if let Some(last) = self.last {
                    self.paint(last, (x, y), k);
                    self.last = Some((x, y));
                }
                Task::none()
            }
            Msg::Up => {
                self.last = None;
                Task::none()
            }
            Msg::Undo => {
                if let Some((m, sel)) = self.undo.pop() {
                    self.mask = Some(m);
                    self.selected = sel;
                    self.info = self.people_info();
                    self.rebuild_overlay();
                }
                Task::none()
            }
            Msg::Clear => {
                self.push_undo();
                if let Some(m) = &mut self.mask {
                    m.pixels_mut().for_each(|p| p.0[0] = 0);
                }
                self.selected.clear();
                self.info = self.people_info();
                self.rebuild_overlay();
                Task::none()
            }
            Msg::FindPeople => {
                self.working = true;
                self.progress = None;
                self.info =
                    crate::i18n::tr("Ищу людей… (в первый раз скачивается модель, ~170 МБ)").into();
                Task::run(people_stream(ctx.app.clone(), pid.to_owned(), n), |p| {
                    wrap(Msg::Progress(p))
                })
            }
            Msg::Progress(Progress::Line(line)) => {
                self.progress = percent(&line).or(self.progress);
                self.info = line.trim().to_owned();
                Task::none()
            }
            Msg::Progress(Progress::Warmed(r)) => {
                if let Err(e) = r {
                    tracing::warn!("masks warm: {e}");
                }
                Task::none()
            }
            Msg::Progress(Progress::Found(r)) => {
                self.working = false;
                self.progress = None;
                match r {
                    Ok(found) => {
                        self.found(found);
                        Task::none()
                    }
                    Err(e) => {
                        self.info = crate::trf!("Ошибка: {e}", "Error: {e}");
                        Task::none()
                    }
                }
            }
            Msg::Engine(e) => {
                self.engine = e;
                Task::none()
            }
            Msg::Hint(h) => {
                self.hint = h;
                Task::none()
            }
            Msg::Erase => self.erase(ctx, pid, n),
            Msg::Started(r) => {
                self.working = false;
                match r {
                    Ok(()) => {
                        self.started = true;
                        Task::none()
                    }
                    Err(e) => Task::done(Message::error(e)),
                }
            }
            Msg::Bg(b) => {
                self.bg = b;
                Task::none()
            }
            Msg::Color(c) => {
                self.color = c;
                Task::none()
            }
            #[cfg(target_os = "macos")]
            Msg::PickColor => Task::done(Message::PickColor(self.color.clone())),
            Msg::Blur(b) => {
                self.blur = b;
                Task::none()
            }
            Msg::Background => {
                self.working = true;
                let spec = BackgroundSpec {
                    base: Some(n),
                    mode: match self.bg {
                        Bg::Transparent => "transparent",
                        Bg::Color => "color",
                        Bg::Blur => "blur",
                    }
                    .into(),
                    color: self.color.clone(),
                    blur: self.blur,
                };
                let (app, pid) = (ctx.app.clone(), pid.to_owned());
                Task::perform(
                    blocking(move || lumo::service::start_background(&app, &pid, spec).map(|_| ())),
                    |r| wrap(Msg::Started(r)),
                )
            }
        }
    }

    /// Like the web: everyone except the largest person is selected at once.
    pub fn found(&mut self, found: People) {
        self.push_undo();
        self.selected.clear();
        if let Some(mask) = &mut self.mask {
            if mask.dimensions() == found.labels.dimensions() {
                for p in found.people.iter().skip(1) {
                    toggle_person(mask, &found.labels, p.id, true);
                    self.selected.insert(p.id);
                }
            }
        }
        self.tool = Tool::Pick;
        self.info = match found.people.len() {
            0 => crate::i18n::tr("Людей не найдено. Закрасьте лишнее кистью.").into(),
            1 => crate::i18n::tr("Найден один человек; он считается главным и не выделен.").into(),
            _ => String::new(),
        };
        self.people = found.people;
        self.labels = Some(found.labels);
        if self.info.is_empty() {
            self.info = crate::trf!(
                "{} Самый крупный считается главным и оставлен.",
                "{} The largest person is kept as the main subject.",
                self.people_info()
            );
        }
        self.rebuild_overlay();
    }

    pub fn pick(&mut self, x: f32, y: f32) {
        let Some(labels) = self.labels.clone() else {
            self.info = crate::i18n::tr("Сначала нажмите «👥 Найти людей».").into();
            return;
        };
        let (px, py) = (x.floor() as u32, y.floor() as u32);
        if px >= labels.width() || py >= labels.height() {
            return;
        }
        let id = labels.get_pixel(px, py).0[0];
        if id == 0 {
            return;
        }
        self.push_undo();
        let on = !self.selected.contains(&id);
        if let Some(mask) = &mut self.mask {
            toggle_person(mask, &labels, id, on);
        }
        if on {
            self.selected.insert(id);
        } else {
            self.selected.remove(&id);
        }
        self.info = self.people_info();
        self.rebuild_overlay();
    }

    /// `k` = screen pixels per image pixel; the brush size is in screen pixels.
    fn paint(&mut self, a: (f32, f32), b: (f32, f32), k: f32) {
        let value = if self.tool == Tool::Eraser { 0 } else { 255 };
        let radius = self.brush / 2.0 / k.max(1e-3);
        if let Some(mask) = &mut self.mask {
            stroke(mask, a, b, radius, value);
            if let Some(labels) = &self.labels {
                for (pixel, label) in mask.pixels_mut().zip(labels.pixels()) {
                    if label.0[0] != 0 && !self.selected.contains(&label.0[0]) {
                        pixel.0[0] = 0;
                    }
                }
            }
        }
        self.rebuild_overlay();
    }

    fn erase(&mut self, ctx: &Ctx, pid: &str, n: u32) -> Task<Message> {
        let Some(mask) = self.mask.clone() else {
            return Task::none();
        };
        if mask_is_empty(&mask) {
            self.info = crate::i18n::tr("Маска пустая: закрасьте кистью или найдите людей.").into();
            return Task::none();
        }
        if self.engine == Engine::Codex && !ctx.capabilities().supports_image_gen {
            return Task::done(Message::error(
                ctx.unavailable(lumo_codex::runner::Role::Image).into(),
            ));
        }
        let keep = self
            .labels
            .as_ref()
            .and_then(|l| keep_mask(l, &self.people, &self.selected));
        self.working = true;
        let (app, pid) = (ctx.app.clone(), pid.to_owned());
        let engine = match self.engine {
            Engine::Lama => "lama",
            Engine::Codex if ctx.app.providers.image == lumo::providers::Provider::Codex => "codex",
            Engine::Codex => "provider",
        };
        let (hint, people) = (self.hint.clone(), self.selected.len() as u32);
        Task::perform(
            blocking(move || {
                let size = lumo::service::source_size(&app, &pid, n)?;
                let mask = lumo_masks::editing::read_mask(&png(&mask)?, size)?;
                let keep = keep
                    .map(|k| lumo_masks::editing::read_mask(&png(&k)?, size))
                    .transpose()?;
                let spec = EraseSpec {
                    base: Some(n),
                    engine: engine.into(),
                    hint,
                    people,
                    mask,
                    keep,
                };
                lumo::service::start_erase(&app, &pid, spec).map(|_| ())
            }),
            |r| wrap(Msg::Started(r)),
        )
    }

    pub fn stage(&self) -> Element<'_, Message> {
        let Some(p) = &self.base else {
            return container(text(crate::i18n::tr("Готовлю превью…")).style(muted))
                .center(Length::Fill)
                .into();
        };
        let mut layers = stack![image(p.handle.clone())
            .content_fit(ContentFit::Contain)
            .width(Length::Fill)
            .height(Length::Fill)];
        if let Some(o) = &self.overlay {
            layers = layers.push(
                image(o.clone())
                    .content_fit(ContentFit::Contain)
                    .width(Length::Fill)
                    .height(Length::Fill),
            );
        }
        layers
            .push(
                canvas_widget(MaskCanvas {
                    width: p.width as f32,
                    height: p.height as f32,
                    brush: self.brush,
                    pick: self.tool == Tool::Pick,
                })
                .width(Length::Fill)
                .height(Length::Fill),
            )
            .into()
    }

    pub fn pane<'a>(&'a self, ctx: &'a Ctx, next: u32, busy: bool) -> Element<'a, Message> {
        let tool = |label: &'a str, t: Tool| {
            button(text(label).size(12.0))
                .style(theme::chosen(self.tool == t))
                .on_press(wrap(Msg::Tool(t)))
        };
        let mut mask = column![
            text(crate::i18n::tr("Маска"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            row![
                tool(crate::i18n::tr("🖌 Кисть"), Tool::Brush),
                tool(crate::i18n::tr("⌫ Ластик"), Tool::Eraser),
                tool(crate::i18n::tr("👆 Люди"), Tool::Pick)
            ]
            .spacing(6),
            row![
                text(crate::i18n::tr("Размер кисти")).width(110),
                slider(4.0..=160.0, self.brush, |v| wrap(Msg::Brush(v))),
                text(format!("{}", self.brush as u32)).width(40)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                button(text(crate::i18n::tr("👥 Найти людей")))
                    .style(theme::secondary)
                    .on_press_maybe(
                        (!self.working && self.base.is_some()).then_some(wrap(Msg::FindPeople))
                    ),
                button(text("↶"))
                    .style(theme::secondary)
                    .on_press(wrap(Msg::Undo)),
                space::horizontal(),
                button(text(crate::i18n::tr("очистить")).size(crate::theme::SMALL))
                    .style(theme::chip)
                    .on_press(wrap(Msg::Clear)),
            ]
            .spacing(6),
        ]
        .spacing(10);
        if let Some(p) = self.progress {
            mask = mask.push(progress_bar(0.0..=1.0, p).girth(6));
        }
        if !self.info.is_empty() {
            mask = mask.push(text(self.info.as_str()).size(12.0).style(muted));
        }

        let codex_note = if ctx.capabilities().supports_image_gen {
            ""
        } else {
            ctx.unavailable(lumo_codex::runner::Role::Image)
        };
        let fill = column![
            text(crate::i18n::tr("Чем заполнить")).size(crate::theme::HEADING).font(crate::theme::STRONG),
            radio(crate::i18n::tr("LaMa — локально, секунды. Хорошо для неба, стен, травы, асфальта."), Engine::Lama, Some(self.engine), |e| wrap(Msg::Engine(e))).style(theme::radio),
            radio(crate::trf!("Генеративная заливка через {}. {codex_note}", "Generative fill via {}. {codex_note}", ctx.app.providers.image), Engine::Codex, Some(self.engine), |e| wrap(Msg::Engine(e))).style(theme::radio),
            text_input(crate::i18n::tr("Что должно быть на месте (необязательно)"), &self.hint).style(crate::theme::input).on_input(|s| wrap(Msg::Hint(s))),
            text(crate::i18n::tr("В обоих случаях меняется только область под маской, остальные пиксели остаются как в оригинале.")).size(crate::theme::SMALL).style(muted),
            super::busy_tip(
                button(text(crate::trf!("Стереть выделенное → v{next}", "Erase Selection → v{next}")))
                    .style(theme::primary)
                    .on_press_maybe((!busy && !self.working).then_some(wrap(Msg::Erase))),
                busy
            ),
        ]
        .spacing(10);

        let mut swatches = Row::new().spacing(6);
        for c in BG_COLORS {
            let color = parse_hex(c).unwrap_or(Color::WHITE);
            let selected = self.color.eq_ignore_ascii_case(c);
            swatches = swatches.push(
                button(space().width(22).height(22))
                    .padding(0)
                    .style(move |t: &Theme, s| {
                        let mut st = theme::secondary(t, s);
                        st.background = Some(color.into());
                        st.border.width = if selected { 2.0 } else { 1.0 };
                        st.border.color = if selected {
                            theme::ACCENT
                        } else {
                            theme::muted(t)
                        };
                        st
                    })
                    .on_press(wrap(Msg::Color(c.into()))),
            );
        }
        let palette = row![
            swatches,
            text_input("#ffffff", &self.color)
                .style(crate::theme::input)
                .on_input(|s| wrap(Msg::Color(s)))
                .width(100),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        #[cfg(target_os = "macos")]
        let palette = palette.push(
            button(text(crate::i18n::tr("Палитра…")))
                .style(theme::secondary)
                .on_press(wrap(Msg::PickColor)),
        );
        let bg = column![
            text(crate::i18n::tr("Фон"))
                .size(crate::theme::HEADING)
                .font(crate::theme::STRONG),
            radio(
                crate::i18n::tr("Удалить, прозрачный PNG"),
                Bg::Transparent,
                Some(self.bg),
                |b| wrap(Msg::Bg(b))
            )
            .style(theme::radio),
            radio(
                crate::i18n::tr("Заменить цветом"),
                Bg::Color,
                Some(self.bg),
                |b| wrap(Msg::Bg(b))
            )
            .style(theme::radio),
            palette,
            radio(
                crate::i18n::tr("Размыть, как портретный режим"),
                Bg::Blur,
                Some(self.bg),
                |b| wrap(Msg::Bg(b))
            )
            .style(theme::radio),
            row![
                text(crate::i18n::tr("Размытие")).width(110),
                slider(5..=100, self.blur, |v| wrap(Msg::Blur(v))),
                text(self.blur.to_string()).width(40)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            super::busy_tip(
                button(text(crate::trf!(
                    "Применить к фону → v{next}",
                    "Apply Background → v{next}"
                )))
                .style(theme::primary)
                .on_press_maybe(
                    (!busy
                        && !self.working
                        && (self.bg != Bg::Color || parse_hex(&self.color).is_some()))
                    .then_some(wrap(Msg::Background))
                ),
                busy
            ),
            text(crate::i18n::tr(
                "Объект находит локальная модель IS-Net (~170 МБ при первом запуске)."
            ))
            .size(crate::theme::SMALL)
            .style(muted),
        ]
        .spacing(10);
        scrollable(column![mask, fill, bg].spacing(22).padding([0, 8]))
            .height(Length::Fill)
            .into()
    }
}

pub fn parse_hex(s: &str) -> Option<Color> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(Color::from_rgb8((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// Brush and click input over the picture, in image pixels.
struct MaskCanvas {
    width: f32,
    height: f32,
    brush: f32,
    pick: bool,
}

#[derive(Default)]
struct PaintState {
    drawing: bool,
}

impl MaskCanvas {
    fn to_image(&self, bounds: Rectangle, p: Point) -> (f32, f32, f32) {
        let (x, y, k) = contain(bounds.width, bounds.height, self.width, self.height);
        ((p.x - x) / k, (p.y - y) / k, k)
    }
}

impl canvas::Program<Message> for MaskCanvas {
    type State = PaintState;

    fn update(
        &self,
        state: &mut PaintState,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                let (x, y, k) = self.to_image(bounds, p);
                state.drawing = !self.pick;
                Some(canvas::Action::publish(wrap(Msg::Down(x, y, k))).and_capture())
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.drawing {
                    let p = cursor.position_from(bounds.position())?;
                    let (x, y, k) = self.to_image(bounds, p);
                    Some(canvas::Action::publish(wrap(Msg::Move(x, y, k))).and_capture())
                } else {
                    Some(canvas::Action::request_redraw())
                }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.drawing =>
            {
                state.drawing = false;
                Some(canvas::Action::publish(wrap(Msg::Up)).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &PaintState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = CanvasFrame::new(renderer, bounds.size());
        if !self.pick {
            if let Some(p) = cursor.position_in(bounds) {
                let ring = Path::circle(p, self.brush / 2.0);
                frame.stroke(
                    &ring,
                    Stroke::default().with_width(2.0).with_color(Color {
                        a: 0.6,
                        ..Color::BLACK
                    }),
                );
                frame.stroke(
                    &ring,
                    Stroke::default().with_width(1.0).with_color(Color::WHITE),
                );
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _state: &PaintState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        match cursor.position_in(bounds) {
            Some(_) if self.pick => mouse::Interaction::Pointer,
            Some(_) => mouse::Interaction::Crosshair,
            None => mouse::Interaction::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn people_fixture() -> (GrayImage, Vec<Component>) {
        let mut labels = GrayImage::new(40, 20);
        for y in 0..20 {
            for x in 0..10 {
                labels.put_pixel(x, y, Luma([1]));
            }
            for x in 20..26 {
                labels.put_pixel(x, y, Luma([2]));
            }
        }
        let people = vec![
            Component {
                id: 1,
                area: 200.0,
                bbox: [0.0, 0.0, 10.0, 20.0],
                score: None,
            },
            Component {
                id: 2,
                area: 120.0,
                bbox: [20.0, 0.0, 26.0, 20.0],
                score: None,
            },
        ];
        (labels, people)
    }

    fn with_mask() -> Erase {
        Erase {
            mask: Some(GrayImage::new(40, 20)),
            ..Erase::default()
        }
    }

    #[test]
    fn biggest_person_stays_and_click_toggles_the_other() {
        let (labels, people) = people_fixture();
        let mut e = with_mask();
        e.found(People { labels, people });
        assert_eq!(e.selected, BTreeSet::from([2]));
        assert_eq!(e.tool, Tool::Pick);
        let m = e.mask.as_ref().unwrap();
        assert_eq!(m.get_pixel(22, 5).0[0], 255);
        assert_eq!(m.get_pixel(5, 5).0[0], 0);
        e.pick(22.5, 5.5);
        assert!(e.selected.is_empty());
        assert_eq!(e.mask.as_ref().unwrap().get_pixel(22, 5).0[0], 0);
        e.pick(2.0, 2.0);
        assert_eq!(e.selected, BTreeSet::from([1]));
    }

    #[test]
    fn unselected_people_are_protected_even_where_painted() {
        let (labels, people) = people_fixture();
        let mut mask = GrayImage::new(40, 20);
        mask.put_pixel(3, 3, Luma([255]));
        let keep = keep_mask(&labels, &people, &BTreeSet::from([2])).unwrap();
        assert_eq!(keep.get_pixel(5, 5).0[0], 255);
        assert_eq!(
            keep.get_pixel(3, 3).0[0],
            255,
            "painted pixel stays protected"
        );
        assert_eq!(
            keep.get_pixel(22, 5).0[0],
            0,
            "selected person is not protected"
        );
        assert!(keep_mask(&labels, &people, &BTreeSet::from([1, 2])).is_none());
        let mut erase = with_mask();
        erase.mask = Some(mask);
        erase.labels = Some(labels);
        erase.people = people;
        erase.selected = BTreeSet::from([2]);
        erase.paint((3.0, 3.0), (5.0, 5.0), 1.0);
        assert_eq!(erase.mask.unwrap().get_pixel(3, 3).0[0], 0);
    }

    #[test]
    fn brush_eraser_and_undo() {
        let mut e = with_mask();
        e.brush = 8.0;
        e.push_undo();
        e.paint((5.0, 5.0), (30.0, 5.0), 1.0);
        assert_eq!(e.mask.as_ref().unwrap().get_pixel(20, 5).0[0], 255);
        e.tool = Tool::Eraser;
        e.push_undo();
        e.paint((20.0, 5.0), (20.0, 5.0), 1.0);
        assert_eq!(e.mask.as_ref().unwrap().get_pixel(20, 5).0[0], 0);
        let ctx_free = |e: &mut Erase| {
            if let Some((m, s)) = e.undo.pop() {
                e.mask = Some(m);
                e.selected = s;
            }
        };
        ctx_free(&mut e);
        assert_eq!(e.mask.as_ref().unwrap().get_pixel(20, 5).0[0], 255);
        ctx_free(&mut e);
        assert!(mask_is_empty(e.mask.as_ref().unwrap()));
    }

    #[test]
    fn codex_fill_is_not_started_when_codex_is_missing() {
        let (_root, mut ctx) = crate::testing::fake_ctx();
        ctx.codex_ok = false;
        let mut erase = with_mask();
        erase.engine = Engine::Codex;
        erase.mask.as_mut().unwrap().put_pixel(1, 1, Luma([255]));
        let _ = erase.erase(&ctx, crate::testing::PID, 3);
        assert!(!erase.working);
        assert!(ctx.app.jobs.running().is_empty());
    }

    #[test]
    fn mask_scales_to_the_source_keeping_the_area() {
        let mut m = GrayImage::new(800, 533);
        stroke(&mut m, (100.0, 100.0), (300.0, 100.0), 20.0, 255);
        let big = lumo_masks::editing::read_mask(&png(&m).unwrap(), (6000, 4000)).unwrap();
        assert_eq!(big.dimensions(), (6000, 4000));
        assert!(big.get_pixel(1500, 750).0[0] > 200);
        assert_eq!(big.get_pixel(5000, 3000).0[0], 0);
    }

    #[test]
    fn progress_lines() {
        assert_eq!(percent("  isnet.onnx: 40% из 170 МБ"), Some(0.4));
        assert_eq!(percent("Скачиваю модель"), None);
        assert_eq!(
            parse_hex("#7c5cff"),
            Some(Color::from_rgb8(0x7c, 0x5c, 0xff))
        );
        assert_eq!(parse_hex("nope"), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fill_and_background_create_versions() {
        let (_t, ctx) = crate::testing::fake_ctx();
        let pid = crate::testing::PID;
        let before = ctx.app.root.load_meta(pid).unwrap().versions.len();
        let size = lumo::service::source_size(&ctx.app, pid, 3).unwrap();
        let mut m = GrayImage::new(size.0, size.1);
        stroke(&mut m, (1.0, 1.0), (3.0, 3.0), 2.0, 255);
        let job = lumo::service::start_erase(
            &ctx.app,
            pid,
            EraseSpec {
                base: Some(3),
                engine: "lama".into(),
                hint: String::new(),
                people: 0,
                mask: m,
                keep: None,
            },
        )
        .unwrap();
        lumo_core::jobs::wait(&job, std::time::Duration::from_secs(10));
        let job = lumo::service::start_background(
            &ctx.app,
            pid,
            BackgroundSpec {
                base: None,
                mode: "blur".into(),
                color: "#ffffff".into(),
                blur: 20,
            },
        )
        .unwrap();
        lumo_core::jobs::wait(&job, std::time::Duration::from_secs(10));
        assert_eq!(
            ctx.app.root.load_meta(pid).unwrap().versions.len(),
            before + 2
        );
    }
}
