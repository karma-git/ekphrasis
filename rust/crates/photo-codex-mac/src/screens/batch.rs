//! Batch progress (requirements R11.3–R11.5, design §6.7).

use std::collections::HashMap;

use iced::widget::image::Handle;
use iced::widget::{button, column, container, image, row, scrollable, space, text};
use iced::{Alignment, ContentFit, Element, Length, Task};
use pc_styles::batches::Batch;

use crate::app::{Message, Route};
use crate::ctx::{blocking, Ctx, Res};
use crate::screens::gallery::muted;
use crate::theme;

#[derive(Debug, Clone)]
pub enum Msg {
    Thumb(String, Res<Handle>),
    Cancel,
}

pub struct BatchScreen {
    pub bid: String,
    pub batch: Option<Batch>,
    thumbs: HashMap<String, Handle>,
}

impl BatchScreen {
    pub fn new(ctx: &Ctx, bid: String) -> (Self, Task<Message>) {
        let mut s = Self {
            bid,
            batch: None,
            thumbs: HashMap::new(),
        };
        let t = s.refresh(ctx);
        (s, t)
    }

    /// Re-read the batch (in memory, cheap) and fetch thumbnails of new results.
    pub fn refresh(&mut self, ctx: &Ctx) -> Task<Message> {
        self.batch = ctx
            .app
            .batches
            .get(&self.bid)
            .map(|b| b.lock().unwrap().clone());
        let Some(batch) = &self.batch else {
            return Task::none();
        };
        let mut tasks = vec![];
        for item in &batch.items {
            let Some(n) = item.n else { continue };
            let key = format!("{}/{n}", item.pid);
            if self.thumbs.contains_key(&key) {
                continue;
            }
            let Ok(meta) = ctx.app.root.load_meta(&item.pid) else {
                continue;
            };
            let Ok(v) = pc_core::store::version(&meta, n) else {
                continue;
            };
            let (cache, root, pid, file) = (
                ctx.cache.clone(),
                ctx.app.root.clone(),
                item.pid.clone(),
                v.file.clone(),
            );
            let k = key.clone();
            self.thumbs
                .insert(key, Handle::from_rgba(1, 1, vec![0, 0, 0, 0]));
            tasks.push(Task::perform(
                blocking(move || cache.thumb(&root, &pid, &file)),
                move |r| Message::Batch(Msg::Thumb(k.clone(), r)),
            ));
        }
        Task::batch(tasks)
    }

    pub fn update(&mut self, ctx: &Ctx, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Thumb(k, Ok(h)) => {
                self.thumbs.insert(k, h);
                Task::none()
            }
            Msg::Thumb(_, Err(e)) => {
                tracing::warn!("batch thumb: {e}");
                Task::none()
            }
            Msg::Cancel => {
                ctx.app.batches.cancel(&self.bid);
                Task::none()
            }
        }
    }

    pub fn view<'a>(&'a self, _ctx: &'a Ctx) -> Element<'a, Message> {
        let Some(b) = &self.batch else {
            return container(
                text(crate::i18n::tr(
                    "Пакет не найден (приложение перезапускалось?)",
                ))
                .style(muted),
            )
            .center(Length::Fill)
            .into();
        };
        let done = b
            .items
            .iter()
            .filter(|i| i.status == "done" || i.status == "error")
            .count();
        let mut head = row![
            button(text(crate::i18n::tr("← Стиль")))
                .style(theme::flat)
                .on_press(Message::Nav(Route::Style(b.style_id.clone()))),
            text(crate::trf!("Пакет «{}»", "Batch “{}”", b.style_name))
                .size(crate::theme::TITLE)
                .font(crate::theme::STRONG),
            text(crate::trf!("{done} из {}", "{done} of {}", b.items.len())).style(muted),
            space::horizontal(),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        if !b.done {
            head = head.push(
                button(text(crate::i18n::tr("Отменить пакет")))
                    .style(theme::danger)
                    .on_press(Message::Batch(Msg::Cancel)),
            );
        }
        let mut list = column![].spacing(8);
        for item in &b.items {
            let status = match item.status.as_str() {
                "queued" => crate::i18n::tr("в очереди").to_owned(),
                "running" if !item.phase.is_empty() => format!("⏳ {}", item.phase),
                "running" => crate::i18n::tr("⏳ обработка").to_owned(),
                "done" => format!(
                    "✓ v{}{}{}",
                    item.n.unwrap_or_default(),
                    item.score
                        .map(|s| format!(" · QA {s}/10"))
                        .unwrap_or_default(),
                    item.seconds
                        .map(|s| crate::trf!(" · {s} с", " · {s} s"))
                        .unwrap_or_default()
                ),
                _ => format!("✖ {}", item.message),
            };
            let thumb: Element<'_, Message> = match item
                .n
                .and_then(|n| self.thumbs.get(&format!("{}/{n}", item.pid)))
            {
                Some(h) => image(h.clone())
                    .content_fit(ContentFit::Cover)
                    .width(96)
                    .height(72)
                    .into(),
                None => container(space()).width(96).height(72).into(),
            };
            let last = item.log.last().cloned().unwrap_or_default();
            list = list.push(
                button(
                    container(
                        row![
                            thumb,
                            column![
                                text(item.name.as_str()).size(crate::theme::TEXT),
                                text(status).size(12.0),
                                text(last).size(crate::theme::SMALL).style(muted)
                            ]
                            .spacing(3)
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .padding(8)
                    .width(Length::Fill)
                    .style(theme::card),
                )
                .style(theme::flat)
                .padding(0)
                .on_press(Message::Nav(Route::Photo(item.pid.clone()))),
            );
        }
        column![head, scrollable(list).height(Length::Fill)]
            .spacing(16)
            .padding([20, 24])
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{fake_ctx_with_codex, FIXTURE_PHOTOS, SID};

    #[tokio::test(flavor = "multi_thread")]
    async fn batch_of_three_finishes_with_two_codex_runs_at_most() {
        let (_t, ctx, codex) = fake_ctx_with_codex();
        *codex.delay.lock().unwrap() = std::time::Duration::from_millis(80);
        let mut style = ctx.app.root.load_style(SID).unwrap();
        style.extra.insert(
            "settings".into(),
            serde_json::json!({"harmonize": false, "qa": false}),
        );
        ctx.app.root.save_style(&style).unwrap();
        let ids: Vec<String> = FIXTURE_PHOTOS.iter().map(|s| (*s).to_owned()).collect();
        let applied = photo_codex::service::apply_style(&ctx.app, SID, &ids, &[], false).unwrap();
        let (mut screen, _) = BatchScreen::new(&ctx, applied.batch_id.unwrap());
        for _ in 0..500 {
            let _ = screen.refresh(&ctx);
            if screen.batch.as_ref().unwrap().done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let b = screen.batch.unwrap();
        assert!(b.items.iter().all(|i| i.status == "done"), "{:?}", b.items);
        assert!(codex.max_active.load(std::sync::atomic::Ordering::SeqCst) <= 2);
        for item in &b.items {
            let meta = ctx.app.root.load_meta(&item.pid).unwrap();
            let v = pc_core::store::current_version(&meta).unwrap();
            assert_eq!(
                v.prompt.as_deref(),
                Some(format!("Стиль «{}»", style.name).as_str())
            );
        }
    }
}
