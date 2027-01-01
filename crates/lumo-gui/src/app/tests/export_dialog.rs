use super::*;
use crate::testing::fake_ctx;
use iced::advanced::widget::{operation, Operation};
use iced::advanced::{clipboard, renderer::Headless};
use iced::futures::StreamExt;
use iced::keyboard::{key::Named, Key};
use iced::{mouse, Event, Renderer, Size};
use iced_runtime::{user_interface, Action, UserInterface};

fn editor(ctx: &Ctx) -> State {
    let mut state = state_with(ctx.clone());
    let _ = state.navigate(Route::Photo(PID.into()));
    let meta = ctx.app.root.load_meta(PID).unwrap();
    let _ = state.update(Message::Photo(photo::Msg::Loaded(Ok(meta))));
    state
}

fn assert_v3(state: &State) {
    assert!(matches!(&state.screen, Screen::Photo(p) if p.pid == PID && p.shown == 3));
}

fn attempt_shortcuts(state: &mut State) {
    for modifiers in [Modifiers::CTRL, Modifiers::LOGO] {
        for key in ["[", "]", "1", "2", "e", "o", "z", ","] {
            let press = Message::Key(Key::Character(key.into()), modifiers, true);
            assert_eq!(state.update(press).units(), 0);
            assert_v3(state);
        }
    }
    for command in [
        Command::Undo,
        Command::Gallery,
        Command::Styles,
        Command::Settings,
        Command::Export,
        Command::Open,
    ] {
        assert_eq!(state.command(command).units(), 0);
    }
    #[cfg(target_os = "macos")]
    let _ = state.update(Message::External(External::Menu("gallery".into())));
    for message in [
        Message::Key(Key::Named(Named::ArrowLeft), Modifiers::NONE, true),
        Message::Neighbor(PID.into(), 1),
        Message::Nav(Route::Gallery),
        Message::Photo(photo::Msg::Show(2)),
    ] {
        assert_eq!(state.update(message).units(), 0);
    }
    assert_v3(state);
    assert!(state.export().is_some());
}

#[tokio::test]
async fn cancel_and_escape_keep_selection_and_restore_commands() {
    let (temp, ctx) = fake_ctx();
    let output = tempfile::tempdir_in(temp.path()).unwrap();
    let mut state = editor(&ctx);
    for dismiss in [
        Message::Photo(photo::Msg::Export(export::Msg::Close)),
        Message::Key(Key::Named(Named::Escape), Modifiers::NONE, true),
    ] {
        let _ = state.command(Command::Export);
        attempt_shortcuts(&mut state);
        let Screen::Photo(p) = &mut state.screen else {
            unreachable!()
        };
        let path = output.path().join("cancelled.png");
        let pending = p
            .export
            .as_mut()
            .unwrap()
            .save(&ctx, move |_| async move { Some(path) });
        for message in outputs(state.update(dismiss)).await {
            let _ = state.update(message);
        }
        assert!(outputs(pending).await.is_empty());
        assert!(state.export().is_none());
        assert_v3(&state);
        assert_eq!(output.path().read_dir().unwrap().count(), 0);
    }
    let _ = state.update(Message::Key(
        Key::Character("[".into()),
        Modifiers::COMMAND,
        true,
    ));
    assert!(matches!(&state.screen, Screen::Photo(p) if p.shown == 2));
    #[cfg(target_os = "linux")]
    let _ = state.update(Message::Key(
        Key::Character("1".into()),
        Modifiers::CTRL,
        true,
    ));
    #[cfg(target_os = "macos")]
    let _ = state.update(Message::External(External::Menu("gallery".into())));
    assert!(matches!(state.screen, Screen::Gallery(_)));
}

#[tokio::test]
async fn refresh_never_falls_back_to_the_new_current_version() {
    let (_temp, ctx) = fake_ctx();
    let mut state = editor(&ctx);
    let _ = state.command(Command::Export);
    let mut meta = ctx.app.root.load_meta(PID).unwrap();
    meta.current = 2;
    let _ = state.update(Message::Photo(photo::Msg::Loaded(Ok(meta.clone()))));
    assert_v3(&state);
    assert!(state.export().unwrap().error.is_none());
    meta.versions.retain(|v| v.n != 3);
    let _ = state.update(Message::Photo(photo::Msg::Loaded(Ok(meta))));
    assert_v3(&state);
    assert!(state
        .export()
        .unwrap()
        .error
        .as_ref()
        .unwrap()
        .contains("v3"));
    let save = state.update(Message::Photo(photo::Msg::Export(export::Msg::Save)));
    assert_eq!(save.units(), 0);
}

#[tokio::test]
async fn save_after_shortcuts_decodes_to_the_opening_version() {
    let (temp, mut ctx) = fake_ctx();
    ctx.app.providers.vision = lumo::providers::Provider::Off;
    ctx.app.providers.image = lumo::providers::Provider::Off;
    ctx.app.jobs.set_current(PID, 2).unwrap();
    let output = tempfile::tempdir_in(temp.path()).unwrap();
    let mut state = editor(&ctx);
    assert!(matches!(&state.screen, Screen::Photo(p) if p.tab == Tab::Tools && p.shown == 2));
    let _ = state.update(Message::Key(
        Key::Character("]".into()),
        Modifiers::COMMAND,
        true,
    ));
    assert_v3(&state);
    let _ = state.command(Command::Export);
    let _ = state.update(Message::Photo(photo::Msg::Export(export::Msg::Format(
        export::Fmt::Png,
    ))));
    attempt_shortcuts(&mut state);
    let Screen::Photo(p) = &mut state.screen else {
        unreachable!()
    };
    // Simulate drift independently of the event guards. The save request
    // must not read the live editor selection even if a guard regresses.
    p.shown = 2;
    p.pid = crate::testing::OTHER.into();
    let path = output.path().join("actual.png");
    let chosen = path.clone();
    let save = p
        .export
        .as_mut()
        .unwrap()
        .save(&ctx, move |name| async move {
            assert!(name.ends_with("-v3.png"));
            Some(chosen)
        });
    for message in outputs(save).await {
        let _ = state.update(message);
    }
    assert!(state.export().is_none());
    let pixels = |file| ctx.app.root.version_image(PID, file).unwrap().to_rgba8();
    let actual = image::open(path).unwrap().to_rgba8();
    assert!(actual == pixels("v3.png"));
    assert!(actual != pixels("v2.png"));
    assert_eq!(ctx.app.root.load_meta(PID).unwrap().current, 2);
}

type Ui<'a> = UserInterface<'a, Message, Theme, Renderer>;

// Run the real widget operations, including iced's chained focus traversal.
async fn apply(ui: &mut Ui<'_>, renderer: &Renderer, task: Task<Message>) {
    let mut actions = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = actions.next().await {
        let Action::Widget(mut op) = action else {
            panic!("expected a focus operation")
        };
        loop {
            ui.operate(renderer, op.as_mut());
            match op.finish() {
                operation::Outcome::Chain(next) => op = next,
                _ => break,
            }
        }
    }
}

fn assert_focus(ui: &mut Ui<'_>, renderer: &Renderer, id: &'static str) {
    let mut op = operation::focusable::find_focused();
    ui.operate(renderer, &mut operation::black_box(&mut op));
    assert!(
        matches!(op.finish(), operation::Outcome::Some(actual) if actual == iced::widget::Id::new(id)),
        "expected focus on {id}"
    );
}

fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        text: match &key {
            Key::Character(s) => Some(s.clone()),
            _ => None,
        },
        modified_key: key.clone(),
        key,
        modifiers,
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        repeat: false,
    })
}

#[tokio::test]
async fn widget_events_trap_focus_and_protect_fields_and_background() {
    let (_temp, ctx) = fake_ctx();
    let mut state = editor(&ctx);
    let mut renderer = Renderer::new(iced::Font::default(), theme::TEXT.into(), Some("tiny-skia"))
        .await
        .unwrap();
    let bounds = Size::new(1280., 800.);
    let mut ui = Ui::build(
        state.view(),
        bounds,
        user_interface::Cache::new(),
        &mut renderer,
    );
    apply(
        &mut ui,
        &renderer,
        iced::widget::operation::focus(export::focus::OPENER),
    )
    .await;
    let cache = ui.into_cache();
    let open = state.command(Command::Export);
    let mut ui = Ui::build(state.view(), bounds, cache, &mut renderer);
    apply(&mut ui, &renderer, open).await;
    assert_focus(&mut ui, &renderer, "quality");
    for (reverse, target) in [
        (false, "long-edge"),
        (false, "strip"),
        (false, "reveal"),
        (false, "cancel"),
        (false, "save"),
        (false, "format"),
        (false, "quality"),
        (false, "long-edge"),
        (true, "quality"),
        (true, "format"),
        (true, "save"),
        (false, "format"),
        (false, "quality"),
    ] {
        apply(&mut ui, &renderer, export::focus::cycle(reverse)).await;
        assert_focus(&mut ui, &renderer, target);
    }
    let mut messages = vec![];
    let events = [
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::COMMAND)),
        press(Key::Character("1".into()), Modifiers::COMMAND),
        press(Key::Character("[".into()), Modifiers::COMMAND),
        press(Key::Character("a".into()), Modifiers::COMMAND),
        Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::NONE)),
        press(Key::Character("8".into()), Modifiers::NONE),
        press(Key::Named(Named::Escape), Modifiers::NONE),
    ];
    let (_, statuses) = ui.update(
        &events,
        mouse::Cursor::Available(iced::Point::new(178., 20.)),
        &mut renderer,
        &mut clipboard::Null,
        &mut messages,
    );
    assert!(
        matches!(messages.as_slice(), [Message::Photo(photo::Msg::Export(export::Msg::Quality(q)))] if q == "8"),
        "{messages:?}"
    );
    let escape = listen(
        events.last().unwrap().clone(),
        *statuses.last().unwrap(),
        window::Id::unique(),
    )
    .unwrap();
    let cache = ui.into_cache();
    let _ = state.update(escape);
    assert_v3(&state);
    assert!(state.export().is_none());
    let mut ui = Ui::build(state.view(), bounds, cache, &mut renderer);
    apply(&mut ui, &renderer, export::focus::cycle(false)).await;
    assert_focus(&mut ui, &renderer, export::focus::OPENER);
}
