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

enum Layer {
    Page {
        frozen: bool,
    },
    Dialog,
    Control {
        id: &'static str,
        action: Box<Message>,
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
        matches!(self, Self::Page { frozen: true })
    }
}

struct FocusLayer<'a> {
    layer: Layer,
    content: Element<'a, Message>,
}

#[derive(Default)]
struct Focus(bool);

impl focusable::Focusable for Focus {
    fn is_focused(&self) -> bool {
        self.0
    }
    fn focus(&mut self) {
        self.0 = true;
    }
    fn unfocus(&mut self) {
        self.0 = false;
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
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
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
            Layer::Control { id, .. } => operation.focusable(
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
        if let Layer::Control { id, action } = &self.layer {
            let focused = &mut tree.state.downcast_mut::<Focus>().0;
            // Keep Space available for holding the original in the AI viewer.
            let space_activates = *id != OPENER
                && matches!(
                    action.as_ref(),
                    Message::Photo(
                        PhotoMsg::Export(_) | PhotoMsg::Delete | PhotoMsg::ConfirmDelete(_)
                    )
                );
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                | Event::Touch(iced::touch::Event::FingerPressed { .. }) => {
                    *focused = cursor.is_over(layout.bounds());
                    shell.request_redraw();
                }
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: Key::Named(key),
                    modifiers,
                    repeat: false,
                    ..
                }) if *focused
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
        if tree.state.downcast_ref::<Focus>().0 && !matches!(cursor, mouse::Cursor::Unavailable) {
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
