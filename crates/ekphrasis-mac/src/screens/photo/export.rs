//! Export dialog (requirement R8, design §6.5).

use std::path::PathBuf;

use ek_imaging::hud::Hud;
use ekphrasis::service::{self, ExportOptions, Format};
use iced::widget::{button, checkbox, column, pick_list, row, text, text_input};
use iced::{Alignment, Element, Task};

use super::{Msg as PhotoMsg, PhotoScreen};
use crate::app::Message;
use crate::ctx::{blocking, Ctx, Res};
use crate::screens::gallery::muted;
use crate::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    Jpeg,
    Webp,
    Png,
}

impl Fmt {
    pub const ALL: [Fmt; 3] = [Fmt::Jpeg, Fmt::Webp, Fmt::Png];
    pub fn format(self) -> Format {
        match self {
            Fmt::Jpeg => Format::Jpeg,
            Fmt::Webp => Format::Webp,
            Fmt::Png => Format::Png,
        }
    }
}

impl std::fmt::Display for Fmt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Fmt::Jpeg => "JPEG",
            Fmt::Webp => "WebP",
            Fmt::Png => "PNG",
        })
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    Open,
    Close,
    Format(Fmt),
    Quality(String),
    MaxSide(String),
    StripMetadata(bool),
    Save,
    Saved(Res<Option<PathBuf>>),
    Reveal,
}

#[derive(Debug, Clone)]
pub struct Export {
    pub fmt: Fmt,
    pub quality: String,
    pub max_side: String,
    pub strip_metadata: bool,
    pub error: Option<String>,
    pub saving: bool,
    overlay: Option<(u32, Hud)>,
}

impl Default for Export {
    fn default() -> Self {
        Self {
            fmt: Fmt::Jpeg,
            quality: "92".into(),
            max_side: String::new(),
            strip_metadata: false,
            error: None,
            saving: false,
            overlay: None,
        }
    }
}

/// Quality 1–100; side empty or ≥ 16.
pub fn parse(form: &Export) -> Result<(u8, Option<u32>), String> {
    let q: u32 = form
        .quality
        .trim()
        .parse()
        .map_err(|_| crate::i18n::tr("Качество — число от 1 до 100").to_owned())?;
    if !(1..=100).contains(&q) {
        return Err(crate::i18n::tr("Качество — число от 1 до 100").into());
    }
    let side = match form.max_side.trim() {
        "" => None,
        s => {
            let v: u32 = s
                .parse()
                .map_err(|_| crate::i18n::tr("Длинная сторона — число не меньше 16").to_owned())?;
            if v < 16 {
                return Err(crate::i18n::tr("Длинная сторона — число не меньше 16").into());
            }
            Some(v)
        }
    };
    Ok((q as u8, side))
}

pub fn update(screen: &mut PhotoScreen, ctx: &Ctx, msg: Msg) -> Task<Message> {
    let wrap = |m: Msg| Message::Photo(PhotoMsg::Export(m));
    match msg {
        Msg::Open => {
            let overlay = if screen.tab == super::Tab::Hud {
                let Some(layer) = screen.hud.export() else {
                    return Task::none();
                };
                Some(layer)
            } else {
                None
            };
            screen.export = Some(Export {
                overlay,
                ..Export::default()
            });
            Task::none()
        }
        Msg::Close => {
            screen.export = None;
            Task::none()
        }
        Msg::Reveal => {
            if let Some(meta) = &screen.meta {
                if let Ok(path) = ek_core::store::version(meta, screen.shown)
                    .and_then(|v| ctx.app.root.version_path(&screen.pid, &v.file))
                {
                    #[cfg(target_os = "linux")]
                    if let Some(folder) = path.parent() {
                        let _ = std::process::Command::new("xdg-open").arg(folder).spawn();
                    }
                    #[cfg(target_os = "macos")]
                    let _ = std::process::Command::new("open")
                        .arg("-R")
                        .arg(path)
                        .spawn();
                }
            }
            Task::none()
        }
        other => {
            let Some(form) = screen.export.as_mut() else {
                return Task::none();
            };
            match other {
                Msg::Format(f) => form.fmt = f,
                Msg::Quality(q) => form.quality = q,
                Msg::MaxSide(s) => form.max_side = s,
                Msg::StripMetadata(strip) => form.strip_metadata = strip,
                Msg::Save => {
                    let (q, side) = match parse(form) {
                        Ok(v) => v,
                        Err(e) => {
                            form.error = Some(e);
                            return Task::none();
                        }
                    };
                    form.error = None;
                    form.saving = true;
                    let options = ExportOptions {
                        format: form.fmt.format(),
                        quality: q,
                        max_side: side,
                        strip_metadata: form.strip_metadata,
                    };
                    return Task::perform(
                        save(
                            ctx.app.clone(),
                            screen.pid.clone(),
                            screen.shown,
                            options,
                            form.overlay.clone(),
                        ),
                        move |r| wrap(Msg::Saved(r)),
                    );
                }
                Msg::Saved(Ok(Some(path))) => {
                    screen.export = None;
                    return Task::done(Message::info(crate::trf!(
                        "Сохранено: {}",
                        "Saved: {}",
                        path.display()
                    )));
                }
                Msg::Saved(Ok(None)) => form.saving = false,
                Msg::Saved(Err(e)) => {
                    form.saving = false;
                    form.error = Some(e);
                }
                Msg::Open | Msg::Close | Msg::Reveal => {}
            }
            Task::none()
        }
    }
}

async fn save(
    app: ekphrasis::app::App,
    pid: String,
    n: u32,
    options: ExportOptions,
    overlay: Option<(u32, Hud)>,
) -> Res<Option<PathBuf>> {
    save_with_dialog(app, pid, n, options, overlay, |name| async move {
        rfd::AsyncFileDialog::new()
            .set_title(crate::i18n::tr("Экспорт"))
            .set_file_name(name)
            .save_file()
            .await
            .map(|file| file.path().to_path_buf())
    })
    .await
}

async fn save_with_dialog<F, Fut>(
    app: ekphrasis::app::App,
    pid: String,
    n: u32,
    options: ExportOptions,
    overlay: Option<(u32, Hud)>,
    choose: F,
) -> Res<Option<PathBuf>>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Option<PathBuf>>,
{
    let out = blocking({
        let app = app.clone();
        move || {
            let overlay = overlay.as_ref().map(|(base, hud)| (*base, hud));
            service::export_with_overlay(&app, &pid, Some(n), options, overlay)
        }
    })
    .await?;
    let Some(path) = choose(out.filename).await else {
        return Ok(None);
    };
    let bytes = out.bytes;
    blocking({
        let path = path.clone();
        move || app.root.write_export(&path, &bytes, true)
    })
    .await?;
    Ok(Some(path))
}

pub fn view(form: &Export, shown: u32) -> Element<'_, Message> {
    let wrap = |m: Msg| Message::Photo(PhotoMsg::Export(m));
    let mut col = column![
        text(if form.overlay.is_some() {
            crate::trf!(
                "Экспорт v{shown} с кнопками PS5",
                "Export v{shown} with PS5 prompts"
            )
        } else {
            crate::trf!("Экспорт v{shown}", "Export v{shown}")
        })
        .size(crate::theme::HEADING)
        .font(crate::theme::STRONG),
        row![
            text(crate::i18n::tr("Формат")).width(150),
            pick_list(Fmt::ALL, Some(form.fmt), move |f| wrap(Msg::Format(f)))
                .style(crate::theme::pick)
                .menu_style(crate::theme::menu)
        ]
        .align_y(Alignment::Center),
        row![
            text(crate::i18n::tr("Качество")).width(150),
            text_input("92", &form.quality)
                .style(crate::theme::input)
                .on_input(move |s| wrap(Msg::Quality(s)))
                .width(120)
        ]
        .align_y(Alignment::Center),
        row![
            text(crate::i18n::tr("Длинная сторона")).width(150),
            text_input(crate::i18n::tr("как есть"), &form.max_side)
                .style(crate::theme::input)
                .on_input(move |s| wrap(Msg::MaxSide(s)))
                .width(120)
        ]
        .align_y(Alignment::Center),
        checkbox(form.strip_metadata)
            .style(theme::checkbox)
            .label(crate::i18n::choose(
                "Удалить EXIF (включая GPS и данные камеры)",
                "Remove EXIF (including GPS and camera data)"
            ))
            .on_toggle_maybe(
                (!form.saving).then_some(move |value| wrap(Msg::StripMetadata(value)))
            ),
        text(crate::i18n::tr("Версия в дереве не меняется."))
            .size(12.0)
            .style(muted),
    ]
    .spacing(12);
    if let Some(e) = &form.error {
        col = col.push(text(e.as_str()).style(|t: &iced::Theme| text::Style {
            color: Some(t.palette().danger),
        }));
    }
    col.push(
        row![
            button(text(crate::i18n::tr("Показать исходный файл")))
                .style(theme::flat)
                .on_press(wrap(Msg::Reveal)),
            iced::widget::space::horizontal(),
            button(text(crate::i18n::tr("Отмена")))
                .style(theme::secondary)
                .on_press(wrap(Msg::Close)),
            button(text(crate::i18n::tr("Сохранить…")))
                .style(theme::primary)
                .on_press_maybe((!form.saving).then_some(wrap(Msg::Save))),
        ]
        .spacing(10),
    )
    .width(440)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx, PID};

    #[test]
    fn fields_are_checked() {
        let mut f = Export::default();
        assert_eq!(parse(&f), Ok((92, None)));
        f.quality = "0".into();
        assert!(parse(&f).is_err());
        f.quality = "100".into();
        f.max_side = "8".into();
        assert!(parse(&f).is_err());
        f.max_side = "2048".into();
        assert_eq!(parse(&f), Ok((100, Some(2048))));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn export_uses_the_draft_on_its_clean_parent_without_saving_a_version() {
        let (root, ctx) = fake_ctx();
        let before = ctx.app.root.load_meta(PID).unwrap();
        let clean = ctx
            .app
            .root
            .version_image(PID, &before.versions[2].file)
            .unwrap();
        let mut draft = Hud::new(["Разбить окно", "Вскрыть", "Скопировать ключ"]);
        draft.position = [0.0, 0.5];
        let path = root.path().join("draft.png");
        let chosen = path.clone();
        let saved = save_with_dialog(
            ctx.app.clone(),
            PID.into(),
            3,
            ExportOptions {
                format: Format::Png,
                quality: 90,
                max_side: None,
                strip_metadata: true,
            },
            Some((2, draft.clone())),
            move |name| async move {
                assert!(name.ends_with("-v3-ps5.png"));
                Some(chosen)
            },
        )
        .await
        .unwrap();
        assert_eq!(saved, Some(path.clone()));
        assert!(image::open(path).unwrap().to_rgba8() == draft.apply(clean).unwrap().to_rgba8());
        assert_eq!(ctx.app.root.load_meta(PID).unwrap(), before);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn export_bytes_match_service_and_keep_meta() {
        let (root, ctx) = fake_ctx();
        let before = ctx.app.root.load_meta(PID).unwrap();
        for fmt in Fmt::ALL {
            let a = service::export(&ctx.app, PID, 3, fmt.format(), 80, None).unwrap();
            let path = root
                .path()
                .join(format!("saved.{}", fmt.format().extension()));
            let chosen = path.clone();
            let saved = save_with_dialog(
                ctx.app.clone(),
                PID.into(),
                3,
                ExportOptions {
                    format: fmt.format(),
                    quality: 80,
                    max_side: None,
                    strip_metadata: false,
                },
                None,
                move |name| async move {
                    assert!(name.ends_with(fmt.format().extension()));
                    Some(chosen)
                },
            )
            .await
            .unwrap();
            assert_eq!(saved, Some(path.clone()));
            assert_eq!(a.bytes, std::fs::read(path).unwrap());
            assert!(a.filename.ends_with(fmt.format().extension()));
        }
        assert_eq!(ctx.app.root.load_meta(PID).unwrap(), before);
    }
}
