//! Export dialog (requirement R8, design §6.5).

pub mod focus;

use std::path::PathBuf;

use iced::widget::{button, checkbox, column, pick_list, row, text, text_input};
use iced::{Alignment, Element, Task};
use lumo::service::{self, ExportOptions, Format};
use lumo_core::meta::PhotoMeta;
use lumo_core::store::{version, Root};
use lumo_imaging::hud::Hud;

use super::{Msg as PhotoMsg, PhotoScreen};
use crate::app::Message;
use crate::ctx::{blocking, Ctx, Res};
use crate::screens::gallery::muted;
use crate::theme;
use focus::control;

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
    Saved(iced::widget::Id, Res<Option<PathBuf>>),
    Checked(iced::widget::Id, Res<()>),
    Reveal,
}

#[derive(Debug, Clone)]
struct Target {
    pid: String,
    n: u32,
    file: String,
    overlay: Option<(u32, Hud)>,
}

impl Target {
    fn matches(&self, meta: &PhotoMeta) -> bool {
        meta.id == self.pid && version(meta, self.n).is_ok_and(|v| v.file == self.file)
    }

    fn unavailable(&self) -> String {
        let n = self.n;
        crate::trf!("Версия v{n} недоступна", "Version v{n} is unavailable")
    }

    // HUD export reads the clean parent, so even a successful render does
    // not establish that the selected version still exists.
    fn check(&self, root: &Root) -> lumo_core::Result<()> {
        if !self.matches(&root.load_meta(&self.pid)?)
            || !root.version_path(&self.pid, &self.file)?.is_file()
        {
            return Err(lumo_core::Error::BadInput(self.unavailable()));
        }
        Ok(())
    }
}

pub struct Export {
    target: Target,
    id: iced::widget::Id,
    preview: Option<iced::widget::image::Handle>,
    pub fmt: Fmt,
    pub quality: String,
    pub max_side: String,
    pub strip_metadata: bool,
    pub error: Option<String>,
    saving: Option<iced::task::Handle>,
    unavailable: bool,
}

impl Export {
    fn new(target: Target) -> Self {
        Self {
            target,
            id: iced::widget::Id::unique(),
            preview: None,
            fmt: Fmt::Jpeg,
            quality: "92".into(),
            max_side: String::new(),
            strip_metadata: false,
            error: None,
            saving: None,
            unavailable: false,
        }
    }

    pub(super) fn check_meta(&mut self, meta: Option<&PhotoMeta>) {
        if !meta.is_some_and(|m| self.target.matches(m)) {
            self.unavailable = true;
            self.saving = None;
            self.error = Some(self.target.unavailable());
        }
    }

    pub(super) fn recheck(&self, ctx: &Ctx) -> Task<Message> {
        let (root, target, id) = (ctx.app.root.clone(), self.target.clone(), self.id.clone());
        Task::perform(blocking(move || target.check(&root)), move |result| {
            wrap(Msg::Checked(id, result))
        })
    }

    pub(super) fn set_preview(&mut self, n: u32, picture: &crate::cache::Picture) {
        if self.target.n == n && self.preview.is_none() {
            self.preview = Some(picture.handle.clone());
        }
    }

    pub(super) fn preview<'a>(&self, screen: &'a PhotoScreen) -> Element<'a, Message> {
        if self.target.overlay.is_some() {
            return screen.hud.stage();
        }
        // Never show a stale, still-loading version, a held original, or
        // unapplied changes from the Tools or Erase tabs.
        match &self.preview {
            Some(handle) => iced::widget::image(handle.clone())
                .width(iced::Length::Fill)
                .height(iced::Length::Fill)
                .content_fit(iced::ContentFit::Contain)
                .into(),
            _ => iced::widget::center(text(crate::i18n::tr("Загрузка…"))).into(),
        }
    }

    pub(crate) fn save<F, Fut>(&mut self, ctx: &Ctx, choose: F) -> Task<Message>
    where
        F: FnOnce(String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Option<PathBuf>> + Send + 'static,
    {
        let (quality, max_side) = match parse(self) {
            Ok(values) => values,
            Err(error) => {
                self.error = Some(error);
                return Task::none();
            }
        };
        self.error = None;
        let options = ExportOptions {
            format: self.fmt.format(),
            quality,
            max_side,
            strip_metadata: self.strip_metadata,
        };
        let id = self.id.clone();
        let (task, handle) = Task::perform(
            save_with_dialog(ctx.app.clone(), self.target.clone(), options, choose),
            move |r| wrap(Msg::Saved(id, r)),
        )
        .abortable();
        self.saving = Some(handle.abort_on_drop());
        task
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

fn wrap(msg: Msg) -> Message {
    Message::Photo(PhotoMsg::Export(msg))
}

pub fn update(screen: &mut PhotoScreen, ctx: &Ctx, msg: Msg) -> Task<Message> {
    match msg {
        Msg::Open => {
            let Some(v) = screen
                .meta
                .as_ref()
                .and_then(|m| version(m, screen.shown).ok())
            else {
                return Task::none();
            };
            if screen.export.is_some() {
                return Task::none();
            }
            let overlay = if screen.tab == super::Tab::Hud {
                let Some(layer) = screen.hud.export(screen.shown) else {
                    return Task::none();
                };
                Some(layer)
            } else {
                None
            };
            screen.holding = false;
            let mut form = Export::new(Target {
                pid: screen.pid.clone(),
                n: v.n,
                file: v.file.clone(),
                overlay,
            });
            if let Some((n, picture)) = &screen.picture {
                form.set_preview(*n, picture);
            }
            screen.export = Some(form);
            focus::initial()
        }
        Msg::Close => {
            screen.export = None;
            Task::done(Message::Changed(crate::events::Source::Disk))
        }
        Msg::Reveal => {
            if let Some(form) = &screen.export {
                if let Ok(path) = ctx
                    .app
                    .root
                    .version_path(&form.target.pid, &form.target.file)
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
                Msg::Checked(id, result) => {
                    if id == form.id && result.is_err() {
                        form.check_meta(None);
                    }
                }
                Msg::Saved(id, _) if id != form.id || form.saving.is_none() => return Task::none(),
                Msg::Saved(_, result) => {
                    form.saving = None;
                    match result {
                        Ok(Some(path)) => {
                            return Task::batch([
                                update(screen, ctx, Msg::Close),
                                Task::done(Message::info(crate::trf!(
                                    "Сохранено: {}",
                                    "Saved: {}",
                                    path.display()
                                ))),
                            ]);
                        }
                        Ok(None) => {}
                        Err(error) => form.error = Some(error),
                    }
                }
                _ if form.saving.is_some() || form.unavailable => return Task::none(),
                Msg::Format(f) => form.fmt = f,
                Msg::Quality(q) => form.quality = q,
                Msg::MaxSide(s) => form.max_side = s,
                Msg::StripMetadata(strip) => form.strip_metadata = strip,
                Msg::Save => return form.save(ctx, choose_file),
                Msg::Open | Msg::Close | Msg::Reveal => {}
            }
            Task::none()
        }
    }
}

async fn choose_file(name: String) -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title(crate::i18n::tr("Экспорт"))
        .set_file_name(name)
        .save_file()
        .await
        .map(|file| file.path().to_path_buf())
}

async fn save_with_dialog<F, Fut>(
    app: lumo::app::App,
    target: Target,
    options: ExportOptions,
    choose: F,
) -> Res<Option<PathBuf>>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Option<PathBuf>>,
{
    let out = blocking({
        let app = app.clone();
        let target = target.clone();
        move || {
            target.check(&app.root)?;
            let overlay = target.overlay.as_ref().map(|(base, hud)| (*base, hud));
            service::export_with_overlay(&app, &target.pid, Some(target.n), options, overlay)
        }
    })
    .await?;
    let Some(path) = choose(out.filename).await else {
        return Ok(None);
    };
    let bytes = out.bytes;
    blocking({
        let path = path.clone();
        move || {
            target.check(&app.root)?;
            app.root.write_export(&path, &bytes, true)
        }
    })
    .await?;
    Ok(Some(path))
}

pub fn view(form: &Export) -> Element<'_, Message> {
    let shown = form.target.n;
    let enabled = form.saving.is_none() && !form.unavailable;
    let next = match form.fmt {
        Fmt::Jpeg => Fmt::Webp,
        Fmt::Webp => Fmt::Png,
        Fmt::Png => Fmt::Jpeg,
    };
    let mut col = column![
        text(if form.target.overlay.is_some() {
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
            control(
                "format",
                Msg::Format(next),
                pick_list(Fmt::ALL, Some(form.fmt), move |f| wrap(Msg::Format(f)))
                    .style(crate::theme::pick)
                    .menu_style(crate::theme::menu)
            )
        ]
        .align_y(Alignment::Center),
        row![
            text(crate::i18n::tr("Качество")).width(150),
            text_input("92", &form.quality)
                .id(focus::QUALITY)
                .style(crate::theme::input)
                .on_input(move |s| wrap(Msg::Quality(s)))
                .width(120)
        ]
        .align_y(Alignment::Center),
        row![
            text(crate::i18n::tr("Длинная сторона")).width(150),
            text_input(crate::i18n::tr("как есть"), &form.max_side)
                .id(focus::SIDE)
                .style(crate::theme::input)
                .on_input(move |s| wrap(Msg::MaxSide(s)))
                .width(120)
        ]
        .align_y(Alignment::Center),
        control(
            "strip",
            Msg::StripMetadata(!form.strip_metadata),
            checkbox(form.strip_metadata)
                .style(theme::checkbox)
                .label(crate::i18n::choose(
                    "Удалить EXIF (включая GPS и данные камеры)",
                    "Remove EXIF (including GPS and camera data)"
                ))
                .on_toggle_maybe(enabled.then_some(move |value| wrap(Msg::StripMetadata(value))))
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
            control(
                "reveal",
                Msg::Reveal,
                button(text(crate::i18n::tr("Показать исходный файл")))
                    .style(theme::flat)
                    .on_press(wrap(Msg::Reveal))
            ),
            iced::widget::space::horizontal(),
            control(
                "cancel",
                Msg::Close,
                button(text(crate::i18n::tr("Отмена")))
                    .style(theme::secondary)
                    .on_press(wrap(Msg::Close))
            ),
            control(
                "save",
                Msg::Save,
                button(text(crate::i18n::tr("Сохранить…")))
                    .style(theme::primary)
                    .on_press_maybe(enabled.then_some(wrap(Msg::Save)))
            ),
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

    fn target() -> Target {
        Target {
            pid: PID.into(),
            n: 3,
            file: "v3.png".into(),
            overlay: None,
        }
    }

    #[test]
    fn fields_are_checked() {
        let mut f = Export::new(target());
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
    async fn cancelling_the_chooser_or_losing_the_version_writes_nothing() {
        let (temp, ctx) = fake_ctx();
        let output = tempfile::tempdir_in(temp.path()).unwrap();
        let options = || ExportOptions {
            format: Format::Png,
            quality: 92,
            max_side: None,
            strip_metadata: false,
        };
        let cancelled =
            save_with_dialog(ctx.app.clone(), target(), options(), |_| async { None }).await;
        assert_eq!(cancelled, Ok(None));

        // The native chooser can stay open while another process changes the library.
        let root = &ctx.app.root;
        let missing = save_with_dialog(ctx.app.clone(), target(), options(), |name| async {
            std::fs::remove_file(root.version_path(PID, "v3.png").unwrap()).unwrap();
            Some(output.path().join(name))
        })
        .await;
        assert!(missing.unwrap_err().contains("v3"));
        let retry = save_with_dialog(ctx.app.clone(), target(), options(), |_| async {
            panic!("missing version reached the chooser")
        })
        .await;
        assert!(retry.is_err());
        assert_eq!(output.path().read_dir().unwrap().count(), 0);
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
            Target {
                overlay: Some((2, draft.clone())),
                ..target()
            },
            ExportOptions {
                format: Format::Png,
                quality: 90,
                max_side: None,
                strip_metadata: true,
            },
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
                target(),
                ExportOptions {
                    format: fmt.format(),
                    quality: 80,
                    max_side: None,
                    strip_metadata: false,
                },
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
