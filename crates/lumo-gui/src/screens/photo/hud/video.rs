//! A clip stays outside the photo library. Only its HUD pack is installed there.
mod codec;
use super::{blocking, pack, t, wrap, Ctx, Editor, Message, Picture, Res};
use crate::{
    app::{Route, Screen},
    theme,
};
use codec::Clip;
use iced::{
    widget::{button, column, container, row, slider, space, text},
    Alignment, Element, Length, Task,
};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone, Debug)]
pub enum Msg {
    Open,
    Opened(Res<Option<(Arc<Clip>, Picture)>>),
    Seek(u16),
    Preview,
    Frame(Arc<Clip>, u16, Res<Picture>),
    Export,
    Saved(Arc<Clip>, Res<Option<PathBuf>>),
}

pub struct Video {
    clip: Arc<Clip>,
    editor: Editor,
    seek: u16,
    frame: u16,
    loading: bool,
}

async fn pick() -> Res<Option<(Arc<Clip>, Picture)>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("Video", &["mp4", "mov", "m4v", "mkv", "webm"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let path = file.path().to_owned();
    blocking(move || {
        let clip = Clip::open(path)?;
        let frame = clip.frame(0.)?;
        Ok(Some((Arc::new(clip), frame)))
    })
    .await
}

async fn save(
    root: lumo_core::store::Root,
    clip: Arc<Clip>,
    draft: super::Hud,
) -> Res<Option<PathBuf>> {
    let name = clip.path.file_stem().unwrap_or_default().to_string_lossy();
    let Some(file) = rfd::AsyncFileDialog::new()
        .add_filter("MP4", &["mp4"])
        .set_file_name(format!("{name}-HUD.mp4"))
        .save_file()
        .await
    else {
        return Ok(None);
    };
    let dest = file.path().with_extension("mp4");
    blocking(move || {
        clip.export(&root, &draft, &dest)?;
        Ok(Some(dest))
    })
    .await
}

impl Video {
    pub fn edit(&mut self, ctx: &Ctx, msg: super::Msg) -> Task<Message> {
        self.editor.update(ctx, msg, "video", 0, true)
    }

    fn seconds(&self) -> f64 {
        (self.clip.duration - 0.1).max(0.) * self.seek as f64 / 1000.
    }

    fn preview(&mut self) -> Task<Message> {
        if self.loading || self.frame == self.seek {
            return Task::none();
        }
        let clip = self.clip.clone();
        let key = clip.clone();
        let seconds = self.seconds();
        let seek = self.seek;
        self.loading = true;
        Task::perform(blocking(move || clip.frame(seconds)), move |r| {
            Message::Video(Msg::Frame(key, seek, r))
        })
    }

    pub fn view(&self) -> Element<'_, Message> {
        let name = self
            .clip
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let (w, h) = self.clip.size;
        let header = row![
            button(text(t("← Галерея", "← Gallery")))
                .style(theme::flat)
                .on_press(Message::Nav(Route::Gallery)),
            text(name).font(theme::STRONG),
            space::horizontal(),
            text(format!("{w} × {h}"))
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let mut left = column![header, self.editor.stage()].spacing(12).padding(14);
        if self.clip.duration > 0.1 {
            left = left.push(
                row![
                    text(if self.loading {
                        "…"
                    } else {
                        t("Кадр", "Frame")
                    }),
                    slider(0..=1000, self.seek, |n| Message::Video(Msg::Seek(n)))
                        .on_release(Message::Video(Msg::Preview)),
                    text(format!(
                        "{:.1} / {:.1} s",
                        self.seconds(),
                        self.clip.duration
                    ))
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
        }
        let side = column![
            text(t("HUD на всём видео", "HUD throughout the clip")).font(theme::STRONG),
            self.editor.pane(None, false)
        ]
        .spacing(10)
        .padding(14);
        row![
            left.width(Length::Fill),
            container(side)
                .width(390)
                .height(Length::Fill)
                .style(theme::panel)
        ]
        .height(Length::Fill)
        .into()
    }
}

pub fn update(screen: &mut Screen, ctx: &Ctx, msg: Msg) -> Task<Message> {
    match msg {
        Msg::Open if matches!(screen, Screen::Gallery(_)) => {
            return Task::perform(pick(), |r| Message::Video(Msg::Opened(r)))
        }
        Msg::Opened(result) if matches!(screen, Screen::Gallery(_)) => {
            let (clip, frame) = match result {
                Ok(Some(v)) => v,
                Ok(None) => return Task::none(),
                Err(e) => return Task::done(Message::error(e)),
            };
            let mut editor = Editor {
                picture: Some(frame),
                shown: Some(0),
                ..Editor::default()
            };
            let root = ctx.app.root.clone();
            let catalog = Task::perform(blocking(move || pack::catalog(&root)), |r| {
                wrap(super::Msg::Packs("video".into(), 0, r))
            });
            let render = editor.render(ctx);
            *screen = Screen::Video(Box::new(Video {
                clip,
                editor,
                seek: 0,
                frame: 0,
                loading: false,
            }));
            return Task::batch([catalog, render]);
        }
        Msg::Saved(key, result) => {
            if let Screen::Video(v) = screen {
                if Arc::ptr_eq(&key, &v.clip) {
                    v.editor.saving = false
                }
            }
            return match result {
                Ok(Some(path)) => Task::done(Message::info(crate::trf!(
                    "MP4 сохранён в {}",
                    "MP4 saved to {}",
                    path.display()
                ))),
                Ok(None) => Task::none(),
                Err(e) => Task::done(Message::error(e)),
            };
        }
        _ => {}
    }
    let Screen::Video(v) = screen else {
        return Task::none();
    };
    match msg {
        Msg::Seek(n) => v.seek = n,
        Msg::Preview => return v.preview(),
        Msg::Frame(key, seek, r) if Arc::ptr_eq(&key, &v.clip) => {
            v.loading = false;
            if seek != v.seek {
                return v.preview();
            }
            match r {
                Ok(p) => {
                    v.editor.picture = Some(p);
                    v.frame = seek;
                }
                Err(e) => {
                    v.seek = v.frame;
                    return Task::done(Message::error(e));
                }
            }
        }
        Msg::Export
            if !v.editor.saving && v.editor.rendering.is_none() && !v.editor.layers.is_empty() =>
        {
            v.editor.saving = true;
            let clip = v.clip.clone();
            return Task::perform(
                save(ctx.app.root.clone(), clip.clone(), v.editor.draft.clone()),
                move |r| Message::Video(Msg::Saved(clip, r)),
            );
        }
        _ => {}
    }
    Task::none()
}
