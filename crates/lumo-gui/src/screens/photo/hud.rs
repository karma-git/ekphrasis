//! A local, editable controller overlay. Render only the small transparent layer
//! when the text changes. A drag updates its position without decoding any photo.

mod controls;
mod packs;
mod stage;
pub mod video;
use lumo_imaging::hud::pack::{self, Pack, Sticker, MAX_STICKERS};

use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::image::Handle;
use iced::widget::{canvas, container, image, text};
use iced::{Element, Length, Task};
use lumo_core::meta::PhotoMeta;
use lumo_core::store::version;
use lumo_imaging::hud::{
    Action, Button, Character, Hud, Layer, Layout, MAX_LABEL, MAX_ROWS, MAX_SCALE, MIN_SCALE,
};

use super::{Msg as PhotoMsg, PhotoScreen, Tab, PICTURE_SIDE};
use crate::app::Message;
use crate::cache::Picture;
use crate::ctx::{blocking, Ctx, Res};
use crate::i18n::choose as t;
use crate::screens::gallery::muted;
type Layers = Vec<(Layer, Picture)>;

#[derive(Debug, Clone)]
pub enum Msg {
    Import,
    Download,
    Thumbnail(Arc<Sticker>, Res<Handle>),
    Packs(String, u32, Res<Vec<Pack>>),
    Imported(Arc<()>, Res<Option<Pack>>),
    PickPack(usize),
    PickAsset(usize),
    Place(bool),
    Loaded(String, u32, Res<Picture>),
    Rendered(Arc<Hud>, Res<Layers>),
    Focus(Layer),
    Hide(Layer),
    Character(Character),
    Alarm(usize),
    ButtonsLeft(bool),
    CarMenu { russian: bool },
    Select(usize),
    Label(usize, String),
    Choose(Button),
    Add,
    Remove(usize),
    Up(usize),
    Scale(u16),
    Opacity(u8),
    Move([f32; 2]),
    Reset,
    Apply,
    Applied(String, u32, Res<PhotoMeta>),
    SavePng,
    Saved(String, u32, Res<Option<PathBuf>>),
}

fn wrap(msg: Msg) -> Message {
    Message::Photo(PhotoMsg::Hud(msg))
}

fn initial() -> Hud {
    Hud::new([
        t("Разбить окно", "Smash window"),
        t("Вскрыть", "Break in"),
        t("Скопировать ключ", "Clone key"),
    ])
}

pub struct Editor {
    packs: Vec<Pack>,
    pack: usize,
    asset: usize,
    install: packs::Install,
    loading: Option<Arc<Sticker>>,
    thumbnail: Option<Handle>,
    shown: Option<u32>,
    base: u32,
    picture: Option<Picture>,
    layers: Layers,
    rendered: Option<Arc<Hud>>,
    rendering: Option<Arc<Hud>>,
    focus: Layer,
    draft: Hud,
    saved: Option<Hud>,
    selected: usize,
    pub saving: bool,
    error: Option<String>,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            packs: vec![],
            pack: 0,
            asset: 0,
            install: packs::Install::Loading,
            loading: None,
            thumbnail: None,
            shown: None,
            base: 0,
            picture: None,
            layers: Vec::new(),
            rendered: None,
            rendering: None,
            focus: Layer::Menu,
            draft: initial(),
            saved: None,
            selected: 0,
            saving: false,
            error: None,
        }
    }
}

impl Editor {
    pub fn open(
        &mut self,
        ctx: &Ctx,
        meta: &PhotoMeta,
        shown: u32,
        current: Option<&(u32, Picture)>,
    ) -> Task<Message> {
        if self.shown == Some(shown) && self.error.is_none() {
            return Task::none();
        }
        *self = Self {
            shown: Some(shown),
            base: shown,
            ..Self::default()
        };
        let source = (|| {
            let frame = version(meta, shown)?;
            if let Some(data) = frame.extra.get("ps5_overlay") {
                let draft: Hud = serde_json::from_value(data.clone())?;
                draft.validate()?;
                self.base = frame.parent.ok_or_else(|| {
                    lumo_core::Error::BadInput("Missing PS5 overlay parent".into())
                })?;
                self.saved = Some(draft.clone());
                self.focus = draft.layers().next().unwrap();
                self.draft = draft;
            }
            Ok::<_, lumo_core::Error>(version(meta, self.base)?.file.clone())
        })();
        let file = match source {
            Ok(file) => file,
            Err(e) => {
                self.error = Some(e.to_string());
                return Task::none();
            }
        };
        let root = ctx.app.root.clone();
        let pid = meta.id.clone();
        let catalog = Task::perform(blocking(move || pack::catalog(&root)), move |r| {
            wrap(Msg::Packs(pid, shown, r))
        });
        if let Some((_, picture)) = current.filter(|(n, _)| *n == self.base) {
            self.picture = Some(picture.clone());
            return Task::batch([catalog, self.render(ctx)]);
        }
        let (root, cache, pid) = (ctx.app.root.clone(), ctx.cache.clone(), meta.id.clone());
        let id = pid.clone();
        Task::batch([
            catalog,
            Task::perform(
                blocking(move || cache.version_picture(&root, &id, &file, Some(PICTURE_SIDE))),
                move |r| wrap(Msg::Loaded(pid, shown, r)),
            ),
        ])
    }

    // At most one preview at a time. If edits arrive while rasterizing, render
    // only the latest draft after this task completes.
    fn render(&mut self, ctx: &Ctx) -> Task<Message> {
        let Some(source) = self.picture.as_ref() else {
            return Task::none();
        };
        if self.rendering.is_some() {
            return Task::none();
        }
        let root = ctx.app.root.clone();
        let size = (source.width, source.height);
        let draft = Arc::new(self.draft.clone());
        let cached = self.layers.clone();
        let previous = self.rendered.clone();
        self.rendering = Some(draft.clone());
        let key = draft.clone();
        Task::perform(
            blocking(move || {
                let mut layers = Vec::new();
                for kind in draft.layers() {
                    if previous
                        .as_ref()
                        .is_some_and(|p| p.same_artwork(&draft, kind))
                    {
                        if let Some(item) = cached.iter().find(|(k, _)| *k == kind) {
                            layers.push(item.clone());
                            continue;
                        }
                    }
                    let pixels = draft.render_layer_in(Some(&root), kind, size)?;
                    let (width, height) = pixels.dimensions();
                    layers.push((
                        kind,
                        Picture {
                            width,
                            height,
                            handle: Handle::from_rgba(width, height, pixels.into_raw()),
                        },
                    ));
                }
                Ok(layers)
            }),
            move |result| wrap(Msg::Rendered(key, result)),
        )
    }

    pub fn export(&self, shown: u32) -> Option<(u32, Hud)> {
        (self.shown == Some(shown)
            && !self.layers.is_empty()
            && self.rendering.is_none()
            && !self.saving)
            .then(|| (self.base, self.draft.clone()))
    }

    pub fn stage(&self) -> Element<'_, Message> {
        if let Some(photo) = self.picture.as_ref().filter(|_| !self.layers.is_empty()) {
            canvas(stage::Stage {
                photo,
                layers: &self.layers,
                draft: &self.draft,
                focus: self.focus,
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        } else if let Some(photo) = self.picture.as_ref().filter(|_| self.error.is_none()) {
            image(photo.handle.clone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(iced::ContentFit::Contain)
                .into()
        } else {
            let label = self.error.as_deref().unwrap_or(t("Загрузка…", "Loading…"));
            container(text(label).style(muted))
                .center(Length::Fill)
                .into()
        }
    }
}

pub fn update(screen: &mut PhotoScreen, ctx: &Ctx, msg: Msg) -> Task<Message> {
    let busy = screen.busy(ctx);
    let editor = &mut screen.hud;
    let n = screen.shown;
    let active = screen.tab == Tab::Hud && editor.shown == Some(n);
    match msg {
        Msg::Applied(ref pid, source, _) if pid != &screen.pid || editor.shown != Some(source) => {
            Task::none()
        }
        Msg::Applied(_, source, result) => {
            editor.saving = false;
            match result {
                Err(e) => Task::done(Message::error(e)),
                Ok(meta) if source != n => screen.update(ctx, PhotoMsg::Loaded(Ok(meta))),
                Ok(meta) => {
                    let current = meta.current;
                    editor.saved = Some(editor.draft.clone());
                    // The file watcher may already have delivered this metadata.
                    // Always select the new version and refresh the regular viewer.
                    let refresh = screen.update(ctx, PhotoMsg::Loaded(Ok(meta)));
                    screen.hud.shown = Some(current);
                    Task::batch([refresh, screen.show(ctx, current)])
                }
            }
        }
        Msg::Apply => {
            if !active
                || editor.saving
                || busy
                || editor.layers.is_empty()
                || editor.rendering.is_some()
                || editor.saved.as_ref() == Some(&editor.draft)
            {
                return Task::none();
            }
            editor.saving = true;
            let (app, pid, base, spec) = (
                ctx.app.clone(),
                screen.pid.clone(),
                editor.base,
                editor.draft.clone(),
            );
            let id = pid.clone();
            Task::perform(
                blocking(move || {
                    lumo_imaging::tools::apply_hud(&app.root, app.jobs.locks(), &id, base, &spec)
                }),
                move |r| wrap(Msg::Applied(pid, n, r)),
            )
        }
        _ => editor.update(ctx, msg, &screen.pid, n, active),
    }
}

impl Editor {
    fn update(&mut self, ctx: &Ctx, msg: Msg, id: &str, n: u32, active: bool) -> Task<Message> {
        let editor = self;
        let draft = &mut editor.draft;
        match msg {
            Msg::Packs(ref pid, source, _)
            | Msg::Loaded(ref pid, source, _)
            | Msg::Saved(ref pid, source, _)
                if pid != id || editor.shown != Some(source) =>
            {
                return Task::none()
            }
            Msg::Thumbnail(key, result) => {
                if !editor
                    .loading
                    .as_ref()
                    .is_some_and(|job| Arc::ptr_eq(job, &key))
                {
                    return Task::none();
                }
                editor.loading = None;
                if editor.selection().as_ref() != Some(key.as_ref()) {
                    return editor.preview(ctx);
                }
                return match result {
                    Ok(handle) => {
                        editor.thumbnail = Some(handle);
                        Task::none()
                    }
                    Err(e) => Task::done(Message::error(e)),
                };
            }
            Msg::Packs(_, _, result) => {
                if matches!(editor.install, packs::Install::Loading) {
                    editor.install = packs::Install::Ready;
                }
                let packs = match result {
                    Ok(packs) => packs,
                    Err(e) => return Task::done(Message::error(e)),
                };
                for p in packs {
                    if !editor.packs.iter().any(|a| a.id == p.id) {
                        editor.packs.push(p)
                    }
                }
                editor.sync_picker();
                return editor.preview(ctx);
            }
            Msg::Imported(key, result) => {
                if !editor.install.finish(&key, result.is_err()) {
                    return Task::none();
                }
                let pack = match result {
                    Err(e) => return Task::done(Message::error(e)),
                    Ok(None) => return Task::none(),
                    Ok(Some(p)) => p,
                };
                let count = pack.assets.len();
                editor.pack = editor
                    .packs
                    .iter()
                    .position(|p| p.id == pack.id)
                    .unwrap_or_else(|| {
                        editor.packs.push(pack);
                        editor.packs.len() - 1
                    });
                editor.asset = 0;
                return Task::batch([
                    editor.preview(ctx),
                    editor.render(ctx),
                    Task::done(Message::info(crate::trf!(
                        "Набор доступен · {count} элементов",
                        "Pack available · {count} assets"
                    ))),
                ]);
            }
            Msg::Loaded(_, _, Ok(picture)) => editor.picture = Some(picture),
            Msg::Loaded(_, _, Err(error)) => {
                editor.error = Some(error);
                return Task::none();
            }
            Msg::Rendered(key, result) => {
                if !editor
                    .rendering
                    .as_ref()
                    .is_some_and(|job| Arc::ptr_eq(job, &key))
                {
                    return Task::none();
                }
                editor.rendering = None;
                if key.layout != draft.layout
                    || key.stickers.len() != draft.stickers.len()
                    || draft.layers().any(|kind| !key.same_artwork(draft, kind))
                {
                    return editor.render(ctx);
                }
                match result {
                    Ok(layers) => {
                        editor.layers = layers;
                        editor.rendered = Some(key);
                        editor.error = None;
                    }
                    Err(e) => {
                        editor.layers.clear();
                        editor.rendered = None;
                        editor.error = Some(e);
                    }
                }
                return Task::none();
            }
            Msg::Saved(_, _, result) => {
                editor.saving = false;
                return match result {
                    Ok(Some(file)) => Task::done(Message::info(crate::trf!(
                        "PNG сохранён в {}",
                        "PNG saved to {}",
                        file.display()
                    ))),
                    Ok(None) => Task::none(),
                    Err(e) => Task::done(Message::error(e)),
                };
            }
            _ if editor.saving || !active => return Task::none(),
            Msg::Import | Msg::Download => {
                return editor.install_pack(ctx, matches!(msg, Msg::Download));
            }
            Msg::PickPack(i) if i < editor.packs.len() => {
                editor.pack = i;
                editor.asset = 0;
                return editor.preview(ctx);
            }
            Msg::PickAsset(i) => {
                editor.asset = i;
                return editor.preview(ctx);
            }
            Msg::Place(replace) => {
                let Some(pack) = editor.packs.get(editor.pack) else {
                    return Task::none();
                };
                let Some(asset) = pack.assets.get(editor.asset) else {
                    return Task::none();
                };
                let next = Sticker::new(pack, asset);
                if replace {
                    let Layer::Sticker(i) = editor.focus else {
                        return Task::none();
                    };
                    let old = &mut draft.stickers[i];
                    old.pack = next.pack;
                    old.asset = next.asset;
                } else if draft.stickers.len() < MAX_STICKERS {
                    if editor.saved.is_none() && *draft == initial() {
                        draft.layout = Layout::Stickers;
                    }
                    editor.focus = Layer::Sticker(draft.stickers.len());
                    draft.stickers.push(next)
                }
            }
            Msg::SavePng if !editor.layers.is_empty() && editor.rendering.is_none() => {
                editor.saving = true;
                let pid = id.to_owned();
                let spec = draft.clone();
                return Task::perform(
                    save_png(ctx.app.root.clone(), spec, editor.focus),
                    move |r| wrap(Msg::Saved(pid, n, r)),
                );
            }
            Msg::Focus(Layer::Sticker(i)) if i < draft.stickers.len() => {
                editor.focus = Layer::Sticker(i);
                editor.sync_picker();
                return editor.preview(ctx);
            }
            Msg::Focus(Layer::Sticker(_)) => return Task::none(),
            Msg::Focus(layer) => {
                editor.focus = layer;
                if draft.layout.visible(layer) {
                    return Task::none();
                }
                // Keep the existing menu where the user placed it.
                if layer == Layer::Switch
                    && draft.switcher == Default::default()
                    && draft.position[0] > 0.53
                    && draft.position[1] > 0.68
                {
                    draft.switcher.position[0] = 0.03;
                }
                draft.layout = match (draft.layout, layer) {
                    (Layout::Stickers, Layer::Menu) => Layout::Menu,
                    (Layout::Stickers, Layer::Switch) => Layout::Switch,
                    _ => Layout::Both,
                };
            }
            Msg::Hide(layer)
                if draft.layers().count() > 1 && draft.layers().any(|k| k == layer) =>
            {
                match layer {
                    Layer::Sticker(i) => {
                        draft.stickers.remove(i);
                    }
                    Layer::Menu => {
                        draft.layout = if draft.layout == Layout::Both {
                            Layout::Switch
                        } else {
                            Layout::Stickers
                        }
                    }
                    Layer::Switch => {
                        draft.layout = if draft.layout == Layout::Both {
                            Layout::Menu
                        } else {
                            Layout::Stickers
                        }
                    }
                }
                editor.focus = draft.layers().next().unwrap();
                editor.sync_picker();
                return Task::batch([editor.preview(ctx), editor.render(ctx)]);
            }
            Msg::Character(active) if draft.layout.visible(Layer::Switch) => {
                editor.focus = Layer::Switch;
                draft.switcher.active = active;
            }
            Msg::Alarm(i) if i < draft.rows.len() => {
                editor.selected = i;
                draft.rows[i].alarm = !draft.rows[i].alarm;
            }
            Msg::ButtonsLeft(left) => draft.buttons_left = left,
            Msg::CarMenu { russian } => {
                draft.car_menu(if russian {
                    ["Отмычка", "Разбить окно"]
                } else {
                    ["Slim Jim", "Smash window"]
                });
                editor.selected = 0;
            }
            Msg::Select(i) if i < draft.rows.len() => {
                editor.selected = i;
                return Task::none();
            }
            Msg::Label(i, value) if i < draft.rows.len() => {
                editor.selected = i;
                draft.rows[i].label = value
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(MAX_LABEL)
                    .collect();
            }
            Msg::Choose(button) => draft.rows[editor.selected].button = button,
            Msg::Add if draft.rows.len() < MAX_ROWS => {
                let button = Button::ALL
                    .into_iter()
                    .find(|b| !draft.rows.iter().any(|row| row.button == *b))
                    .unwrap_or(Button::Cross);
                editor.selected = draft.rows.len();
                draft.rows.push(Action::new("", button));
            }
            Msg::Remove(i) if draft.rows.len() > 1 && i < draft.rows.len() => {
                draft.rows.remove(i);
                editor.selected = i.min(draft.rows.len() - 1);
            }
            Msg::Up(i) if i > 0 && i < draft.rows.len() => {
                draft.rows.swap(i, i - 1);
                editor.selected = i - 1;
            }
            Msg::Move(pos) if pos.iter().all(|v| v.is_finite()) => {
                let position = pos.map(|v| v.clamp(0., 1.));
                match editor.focus {
                    Layer::Sticker(i) => draft.stickers[i].position = position,
                    Layer::Menu => draft.position = position,
                    Layer::Switch => draft.switcher.position = position,
                }
                return Task::none();
            }
            Msg::Scale(scale) => {
                let scale = scale.clamp(MIN_SCALE, MAX_SCALE);
                match editor.focus {
                    Layer::Sticker(i) => draft.stickers[i].scale = scale,
                    Layer::Menu => draft.scale = scale,
                    Layer::Switch => draft.switcher.scale = scale,
                }
            }
            Msg::Opacity(value) => {
                let opacity = value.clamp(1, 100);
                match editor.focus {
                    Layer::Sticker(i) => draft.stickers[i].opacity = value,
                    Layer::Menu => draft.opacity = opacity,
                    Layer::Switch => draft.switcher.opacity = opacity,
                }
            }
            Msg::Reset => {
                *draft = initial();
                editor.selected = 0;
                editor.focus = Layer::Menu;
            }
            _ => return Task::none(),
        }
        editor.render(ctx)
    }
}

async fn save_png(root: lumo_core::store::Root, draft: Hud, focus: Layer) -> Res<Option<PathBuf>> {
    let filename = match (focus, draft.switcher.active) {
        (Layer::Sticker(_), _) => "overlay.png",
        (Layer::Menu, _) => "PS5.png",
        (Layer::Switch, Character::Jason) => "PS5-Jason.png",
        (Layer::Switch, Character::Lucia) => "PS5-Lucia.png",
    };
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title(t("Кнопки PS5 без фона", "Transparent PS5 layer"))
        .add_filter("PNG", &["png"])
        .set_file_name(filename)
        .save_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_path_buf();
    blocking(move || {
        let layer = draft.render_layer_in(Some(&root), focus, (4800, 4800))?;
        let bytes = lumo_imaging::export::encode(
            &layer.into(),
            lumo_imaging::export::Format::Png,
            100,
            None,
        )?;
        root.write_export(&path, &bytes, true)?;
        Ok(Some(path))
    })
    .await
}
