//! Batch progress (requirements R11.3–R11.5, design §6.7).

use std::collections::HashMap;

use crate::i18n::choose;
use iced::widget::image::Handle;
use iced::widget::{button, column, container, image, row, scrollable, space, text};
use iced::{Alignment, ContentFit, Element, Length, Task};
use lumo_styles::batches::{Action, Batch, State};

use crate::app::{Message, Route};
use crate::ctx::{blocking, Ctx, Res};
use crate::screens::gallery::muted;
use crate::theme;

#[derive(Debug, Clone)]
pub enum Msg {
    Thumb(String, Res<Handle>),
    Control(Action),
    Tweak,
}

pub(super) fn label(b: &Batch) -> &'static str {
    match b.state {
        State::Running if b.testing => choose("Пробная серия", "Testing"),
        State::Running => choose("Обработка", "Running"),
        State::Pausing => choose("Завершение активных кадров", "Finishing active photos"),
        State::Paused => choose("Пауза", "Paused"),
        State::Review => choose("Проверка пробы", "Review samples"),
        State::Cancelling => choose("Отмена", "Cancelling"),
        State::Cancelled => choose("Отменено", "Cancelled"),
        State::Done if b.failed() => choose("Есть ошибки", "Some failed"),
        State::Done => choose("Готово", "Done"),
        State::RolledBack => choose("Проба отменена", "Rolled back"),
    }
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

    /// Refresh the active or saved batch and fetch previews of new results.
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
            let versions = [item.n, (batch.testing && item.sample).then_some(item.base)];
            for n in versions.into_iter().flatten() {
                let key = format!("{}/{n}", item.pid);
                if self.thumbs.contains_key(&key) {
                    continue;
                }
                let Ok(meta) = ctx.app.root.load_meta(&item.pid) else {
                    continue;
                };
                let Ok(v) = lumo_core::store::version(&meta, n) else {
                    continue;
                };
                self.thumbs
                    .insert(key.clone(), Handle::from_rgba(1, 1, vec![0, 0, 0, 0]));
                tasks.push(Task::perform(
                    ctx.cache.clone().load_thumb(
                        ctx.app.root.clone(),
                        item.pid.clone(),
                        v.file.clone(),
                    ),
                    move |r| Message::Batch(Msg::Thumb(key.clone(), r)),
                ));
            }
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
            Msg::Control(action) => self.control(ctx, action, false),
            Msg::Tweak => self.control(ctx, Action::Rollback, true),
        }
    }

    fn control(&self, ctx: &Ctx, action: Action, tweak: bool) -> Task<Message> {
        let Some(batch) = &self.batch else {
            return Task::none();
        };
        let queue = ctx.app.batches.clone();
        let id = self.bid.clone();
        let route = if tweak {
            Route::Tweak(
                batch.style_id.clone(),
                batch.items.iter().map(|i| i.pid.clone()).collect(),
                batch.from_original,
            )
        } else {
            Route::Batch(id.clone())
        };
        Task::perform(
            blocking(move || queue.control(&id, action)),
            move |result| match result {
                Ok(()) => Message::Nav(route.clone()),
                Err(e) => Message::error(e),
            },
        )
    }

    fn photo(&self, pid: &str, version: Option<u32>, width: f32) -> Element<'_, Message> {
        let height = width * 0.75;
        match version.and_then(|n| self.thumbs.get(&format!("{pid}/{n}"))) {
            Some(h) => image(h.clone())
                .content_fit(ContentFit::Contain)
                .width(width)
                .height(height)
                .into(),
            None => container(space()).width(width).height(height).into(),
        }
    }

    pub fn view<'a>(&'a self, _ctx: &'a Ctx) -> Element<'a, Message> {
        let Some(b) = &self.batch else {
            return container(text(choose("Пакет не найден", "Batch not found")).style(muted))
                .center(Length::Fill)
                .into();
        };
        let done = b
            .items
            .iter()
            .filter(|i| i.status == "done" || i.status == "error")
            .count();
        let head = row![
            button(text(crate::i18n::tr("← Стиль")))
                .style(theme::flat)
                .on_press(Message::Nav(Route::Style(b.style_id.clone()))),
            text(crate::trf!("Пакет «{}»", "Batch “{}”", b.style_name))
                .size(crate::theme::TITLE)
                .font(crate::theme::STRONG),
            text(crate::trf!("{done} из {}", "{done} of {}", b.items.len())).style(muted),
            space::horizontal(),
            text(label(b)).style(muted),
        ]
        .spacing(12)
        .align_y(Alignment::Center);
        let mut actions = row![].spacing(10).align_y(Alignment::Center);
        let control = |action| Message::Batch(Msg::Control(action));
        if b.state == State::Running {
            actions = actions.push(
                button(text(choose("Пауза", "Pause")))
                    .style(theme::secondary)
                    .on_press(control(Action::Pause)),
            );
        }
        if b.state == State::Paused {
            actions = actions.push(
                button(text(choose("Продолжить", "Resume")))
                    .style(theme::primary)
                    .on_press(control(Action::Resume)),
            );
        }
        if matches!(b.state, State::Review | State::Done) && b.failed() {
            actions = actions.push(
                button(text(choose("Повторить ошибки", "Retry failed")))
                    .style(theme::primary)
                    .on_press(control(Action::Retry)),
            );
        }
        if b.state == State::Review {
            actions = actions
                .push(
                    button(text(choose(
                        "Применить к остальным",
                        "Approve & run remaining",
                    )))
                    .style(theme::primary)
                    .on_press_maybe((!b.failed()).then_some(control(Action::Approve))),
                )
                .push(
                    button(text(choose("Настроить стиль", "Tweak style")))
                        .style(theme::secondary)
                        .on_press(Message::Batch(Msg::Tweak)),
                );
        }
        if b.testing && matches!(b.state, State::Review | State::Paused | State::Cancelled) {
            actions = actions.push(
                button(text(choose("Откатить пробу", "Roll back samples")))
                    .style(theme::secondary)
                    .on_press(control(Action::Rollback)),
            );
        }
        if matches!(
            b.state,
            State::Running | State::Paused | State::Pausing | State::Review
        ) {
            actions = actions.push(
                button(text(crate::i18n::tr("Отменить пакет")))
                    .style(theme::danger)
                    .on_press(control(Action::Cancel)),
            );
        }
        let mut list = column![].spacing(8);
        if let Some(error) = &b.queue_error {
            list = list.push(text(error.as_str()));
        }
        if b.testing {
            list = list.push(text(choose("До → После", "Before → After")).style(muted));
        }
        for item in &b.items {
            if b.testing && !item.sample {
                continue;
            }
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
            let thumb: Element<'_, Message> = if b.testing {
                row![
                    self.photo(&item.pid, Some(item.base), 240.),
                    self.photo(&item.pid, item.n, 240.)
                ]
                .spacing(8)
                .into()
            } else {
                self.photo(&item.pid, item.n, 96.)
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
        column![head, actions.wrap(), scrollable(list).height(Length::Fill)]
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
        let applied = lumo::service::apply_style(&ctx.app, SID, &ids, &[], false).unwrap();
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
            let v = lumo_core::store::current_version(&meta).unwrap();
            assert_eq!(
                v.prompt.as_deref(),
                Some(format!("Стиль «{}»", style.name).as_str())
            );
        }
    }
}
