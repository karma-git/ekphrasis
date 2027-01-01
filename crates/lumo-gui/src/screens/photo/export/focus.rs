//! iced buttons, checkboxes and pick lists are pointer-only. Include them in
//! the editor and Export focus orders alongside native text inputs.
use iced::advanced::{
    layout, mouse, overlay, renderer,
    widget::{
        self,
        operation::{self, focusable},
        tree, Id, Operation, Tree,
    },
    Clipboard, Layout, Renderer as _, Shell, Widget,
};
use iced::keyboard::{self, key::Named, Key};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Task, Theme, Vector};

use super::{wrap, Msg, PhotoMsg};
use crate::app::Message;

pub const OPENER: &str = "export";
pub const QUALITY: &str = "quality";
pub const SIDE: &str = "long-edge";
const FORM: &str = "export-form";

// A queued focus task must not move focus in the editor after dismissal.
fn scoped(op: impl Operation<Message> + 'static) -> Task<Message> {
    widget::operate(operation::scope(Id::new(FORM), op))
}

pub fn initial() -> Task<Message> {
    scoped(focusable::focus(Id::new(QUALITY)))
}

pub fn cycle(backwards: bool) -> Task<Message> {
    // iced's built-in next/previous operations clear focus at the ends.
    widget::operate(focusable::count()).then(move |count| match (backwards, count.focused) {
        (true, None | Some(0)) => scoped(focusable::focus(Id::new("save"))),
        (false, Some(i)) if i + 1 == count.total => scoped(focusable::focus(Id::new("format"))),
        (true, _) => scoped(focusable::focus_previous()),
        (false, _) => scoped(focusable::focus_next()),
    })
}

/// Keep the same page tree (including the invoking control's focus and
/// selection) below Export. While the dialog is open, only draw that page.
pub fn page<'a>(
    page: Element<'a, Message>,
    form: Option<&'a super::Export>,
) -> Element<'a, Message> {
    let base = Layer::Page {
        frozen: form.is_some(),
    }
    .wrap(page);
    match form {
        None => iced::widget::stack![base].into(),
        Some(form) => crate::app::modal(
            base,
            iced::widget::container(Layer::Dialog.wrap(super::view(form))).id(FORM),
        ),
    }
}

pub fn control<'a>(
    id: &'static str,
    action: Msg,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    Layer::Control {
        id,
        action: Box::new(wrap(action)),
    }
    .wrap(content.into())
}

/// Give the pointer and keyboard the same action and focus indicator.
pub fn button<'a>(
    id: &'static str,
    action: Message,
    button: iced::widget::Button<'a, Message>,
) -> Element<'a, Message> {
    let content = button.on_press(action.clone());
    Layer::Control {
        id,
        action: Box::new(action),
    }
    .wrap(content.into())
}

/// Give a pointer-driven control its own keyboard bindings. Intercept double
/// clicks before the inner slider captures the press.
pub fn input<'a>(
    id: &'static str,
    content: impl Into<Element<'a, Message>>,
    reset: Option<Message>,
    on_key: impl Fn(Named, keyboard::Modifiers) -> Option<Message> + 'static,
) -> Element<'a, Message> {
    Layer::Input {
        id,
        reset: reset.map(Box::new),
        on_key: Box::new(on_key),
    }
    .wrap(content.into())
}

pub(crate) fn visibility(content: Element<'_, Message>, hidden: bool) -> Element<'_, Message> {
    Layer::Panel(hidden).wrap(content)
}

pub(crate) fn editor(content: Element<'_, Message>) -> Element<'_, Message> {
    Layer::Editor.wrap(content)
}

pub(crate) fn grip(
    content: Element<'_, Message>,
    press: impl Fn(iced::Point) -> Message + 'static,
) -> Element<'_, Message> {
    Layer::Grip(Box::new(press)).wrap(content)
}

pub(crate) fn reveal_focus(content: Element<'_, Message>) -> Element<'_, Message> {
    Layer::Scroll.wrap(content)
}

enum Layer {
    Editor,
    Grip(Box<dyn Fn(iced::Point) -> Message>),
    Scroll,
    Panel(bool),
    Page {
        frozen: bool,
    },
    Dialog,
    Control {
        id: &'static str,
        action: Box<Message>,
    },
    Input {
        id: &'static str,
        reset: Option<Box<Message>>,
        on_key: Box<dyn Fn(Named, keyboard::Modifiers) -> Option<Message>>,
    },
}

impl Layer {
    fn wrap(self, content: Element<'_, Message>) -> Element<'_, Message> {
        Element::new(FocusLayer {
            layer: self,
            content,
        })
    }

    fn frozen(&self) -> bool {
        matches!(self, Self::Page { frozen: true } | Self::Panel(true))
    }
}

struct FocusLayer<'a> {
    layer: Layer,
    content: Element<'a, Message>,
}

#[derive(Default)]
struct Focus {
    focused: bool,
    previous_click: Option<mouse::Click>,
    last_target: Option<RevealTarget>,
}

impl focusable::Focusable for Focus {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn focus(&mut self) {
        self.focused = true;
    }
    fn unfocus(&mut self) {
        self.focused = false;
    }
}

impl Widget<Message, Theme, Renderer> for FocusLayer<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Focus>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(Focus::default())
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.children[0].diff(&self.content);
    }
    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        if matches!(self.layer, Layer::Scroll) {
            reveal(&mut self.content, tree, Layout::new(&node), renderer);
        }
        node
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        match self.layer {
            Layer::Page { frozen: true } => {}
            Layer::Control { id, .. } | Layer::Input { id, .. } => operation.focusable(
                Some(&Id::new(id)),
                layout.bounds(),
                tree.state.downcast_mut::<Focus>(),
            ),
            _ => self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout,
                renderer,
                operation,
            ),
        }
        if matches!(self.layer, Layer::Scroll) {
            reveal(&mut self.content, tree, layout, renderer);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if self.layer.frozen() {
            return;
        }
        let pressed = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(iced::touch::Event::FingerPressed { .. })
        );
        let toggle = matches!(
            event,
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::F8),
                ..
            })
        );
        if toggle && matches!(self.layer, Layer::Scroll) {
            tree.state.downcast_mut::<Focus>().last_target = None;
        }
        if matches!(self.layer, Layer::Editor) {
            // A captured press never reaches the lower layer. Clear its old
            // focus before the stack assigns the new owner, even while hidden.
            if pressed {
                self.content.as_widget_mut().operate(
                    &mut tree.children[0],
                    layout,
                    renderer,
                    &mut focusable::unfocus(),
                );
            }
            if toggle {
                // Complete pointer state before freezing either layer. No
                // hit target or published release action can activate a button.
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                    layout,
                    mouse::Cursor::Unavailable,
                    renderer,
                    clipboard,
                    &mut Shell::new(&mut Vec::new()),
                    viewport,
                );
            }
        }
        if let Layer::Grip(start) = &self.layer {
            if pressed {
                if let Some(point) = cursor.position_in(layout.bounds()) {
                    shell.publish(start(point));
                    shell.capture_event();
                    return;
                }
            }
        }
        if let Layer::Dialog = self.layer {
            if matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(_))
                    | Event::Touch(iced::touch::Event::FingerPressed { .. })
            ) && !cursor.is_over(layout.bounds())
            {
                shell.capture_event();
                return;
            }
            // Leave Tab and Escape to the app even if a field would capture
            // them. Some platforms send printable text for commands like
            // Ctrl+1. Let iced handle field shortcuts only.
            if let Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                physical_key,
                ..
            }) = event
            {
                if matches!(key, Key::Named(Named::Escape | Named::Tab)) {
                    return;
                }
                if modifiers.command()
                    && matches!(key, Key::Character(_))
                    && !matches!(key.to_latin(*physical_key), Some('a' | 'c' | 'v' | 'x'))
                {
                    shell.capture_event();
                    return;
                }
            }
        }
        let state = tree.state.downcast_mut::<Focus>();
        if matches!(self.layer, Layer::Control { .. } | Layer::Input { .. })
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    | Event::Touch(iced::touch::Event::FingerPressed { .. })
            )
        {
            state.focused = cursor.is_over(layout.bounds());
            shell.request_redraw();
        }
        if let Layer::Input { on_key, reset, .. } = &self.layer {
            match event {
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(key),
                    modifiers,
                    ..
                }) => {
                    if state.focused {
                        if let Some(message) = on_key(*key, *modifiers) {
                            shell.publish(message);
                            shell.capture_event();
                        }
                    }
                    // iced sliders also handle arrows under the pointer. Only
                    // the focused adjustment should change.
                    return;
                }
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                    if let (Some(reset), Some(position)) =
                        (reset, cursor.position_over(layout.bounds()))
                    {
                        let click =
                            mouse::Click::new(position, mouse::Button::Left, state.previous_click);
                        state.previous_click = Some(click);
                        if click.kind() == mouse::click::Kind::Double {
                            shell.publish(reset.as_ref().clone());
                            shell.capture_event();
                            return;
                        }
                    }
                }
                _ => {}
            }
        }
        if let Layer::Control { id, action } = &self.layer {
            // Keep Space available for holding the original in the AI viewer.
            let space_activates = *id != OPENER
                && matches!(
                    action.as_ref(),
                    Message::Photo(
                        PhotoMsg::Export(_)
                            | PhotoMsg::Delete
                            | PhotoMsg::ConfirmDelete(_)
                            | PhotoMsg::Tools(_)
                    )
                );
            match event {
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(key),
                    modifiers,
                    repeat: false,
                    ..
                }) if state.focused
                    && modifiers.is_empty()
                    && (*key == Named::Enter || (*key == Named::Space && space_activates)) =>
                {
                    shell.publish(action.as_ref().clone());
                    shell.capture_event();
                    return;
                }
                _ => {}
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.layer.frozen() {
            return mouse::Interaction::None;
        }
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if matches!(self.layer, Layer::Panel(true)) {
            return;
        }
        let cursor = if self.layer.frozen() {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        // A scrollable supplies an unavailable cursor when the pointer leaves
        // its viewport. Keyboard focus is independent of pointer position.
        if tree.state.downcast_ref::<Focus>().focused {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds().expand(4.0),
                    border: iced::border::rounded(6)
                        .width(2)
                        .color(theme.palette().primary),
                    ..Default::default()
                },
                iced::Color::TRANSPARENT,
            );
        }
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        if self.layer.frozen() {
            return None;
        }
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[derive(PartialEq)]
struct RevealTarget {
    id: Option<Id>,
    // Full unscrolled bounds distinguish anonymous siblings on the same row.
    ring: Rectangle,
    viewport_height: f32,
}

// This wrapper owns exactly one scrollable. Its child bounds are unscrolled.
// Reposition only when the focus target or viewport changes so ordinary wheel
// scrolling remains available while a control has focus.
fn reveal(
    content: &mut Element<'_, Message>,
    tree: &mut Tree,
    layout: Layout<'_>,
    renderer: &Renderer,
) {
    use operation::scrollable::{AbsoluteOffset, Scrollable};
    #[derive(Default)]
    struct Target {
        focused: Option<(Option<Id>, Rectangle)>,
        offset: f32,
        destination: Option<f32>,
    }
    impl Operation for Target {
        fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
            visit(self)
        }
        fn focusable(
            &mut self,
            id: Option<&Id>,
            bounds: Rectangle,
            state: &mut dyn focusable::Focusable,
        ) {
            if state.is_focused() {
                // iced rounds the scroll translation. Reserve one extra pixel.
                self.focused = Some((id.cloned(), bounds.expand(5.)));
            }
        }
        fn scrollable(
            &mut self,
            _: Option<&Id>,
            _: Rectangle,
            _: Rectangle,
            translation: Vector,
            state: &mut dyn Scrollable,
        ) {
            self.offset = translation.y;
            if let Some(y) = self.destination {
                state.scroll_to(AbsoluteOffset {
                    x: None,
                    y: Some(y),
                });
            }
        }
    }
    let mut target = Target::default();
    let mut visit = |op: &mut Target| {
        content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, op)
    };
    visit(&mut target);
    let bounds = layout.bounds();
    let state = tree.state.downcast_mut::<Focus>();
    let next = target.focused.take().map(|(id, ring)| RevealTarget {
        id,
        ring: ring - Vector::new(bounds.x, bounds.y),
        viewport_height: bounds.height,
    });
    if next == state.last_target {
        return;
    }
    state.last_target = next;
    if let Some(focus) = &state.last_target {
        let bottom = focus.ring.y + focus.ring.height - focus.viewport_height;
        let y = target.offset.min(focus.ring.y).max(bottom);
        if y != target.offset {
            target.destination = Some(y);
            visit(&mut target);
        }
    }
}
