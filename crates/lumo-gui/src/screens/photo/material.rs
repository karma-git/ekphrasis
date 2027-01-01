//! Local Tools experiment. All coordinates here are logical stage pixels.
use super::{export::focus, theme, tools, Message, Msg};
use iced::{
    keyboard::{key::Named, Key},
    mouse,
    wgpu::*,
    widget::{column, container, image::Handle, mouse_area, opaque, shader, stack, text},
    Element,
    Length::Fill,
    Point, Rectangle, Size,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mode {
    Solid,
    Frosted,
    Lens,
}
#[derive(Clone, Copy, Debug)]
pub enum Event {
    Start(Point),
    Move(Point, Size),
    Stop,
}
#[derive(Default)]
pub(super) struct Panel {
    pub mode: Option<Mode>,
    position: Option<Point>,
    drag: Option<Point>,
    hidden: bool,
    small: bool,
}
fn message(event: Event) -> Message {
    Message::Photo(Msg::Panel(event))
}

impl Panel {
    pub fn local() -> Self {
        use lumo::environment::{var, var_os};
        let reduced = var_os("LUMO_REDUCE_TRANSPARENCY").is_some()
            || var_os("LUMO_DISABLE_GPU_EFFECTS").is_some();
        Self::configured(var("LUMO_TOOLS_PANEL").ok().as_deref(), reduced)
    }

    fn configured(setting: Option<&str>, reduced: bool) -> Self {
        let mode = match setting {
            Some("solid") => Mode::Solid,
            Some("frosted") => Mode::Frosted,
            Some("lens") => Mode::Lens,
            _ => return Self::default(),
        };
        Self {
            mode: Some(if reduced { Mode::Solid } else { mode }),
            ..Self::default()
        }
    }
    pub fn zoom(&self) -> f32 {
        if self.small {
            0.8
        } else {
            1.
        }
    }
    pub fn key(&mut self, key: &Key) -> bool {
        if self.mode.is_none() {
            return false;
        }
        match key {
            // Resume the visible focus order on the first Tab after hiding.
            Key::Named(Named::Tab) if self.hidden => self.hidden = false,
            Key::Named(Named::F8) => {
                self.hidden = !self.hidden;
                self.drag = None
            }
            Key::Named(Named::F7) => self.small = !self.small,
            _ => return false,
        }
        true
    }
    fn bounds(&self, size: Size) -> Rectangle {
        let width = size.width.min(324.);
        let height = size.height.min(550.);
        let p = self
            .position
            .unwrap_or(Point::new(size.width - width - 24., 8.));
        Rectangle::new(
            Point::new(
                p.x.clamp(0., size.width - width),
                p.y.clamp(0., size.height - height),
            ),
            Size::new(width, height),
        )
    }
    pub fn update(&mut self, event: Event) {
        match event {
            Event::Start(point) => self.drag = Some(point),
            Event::Stop => self.drag = None,
            Event::Move(p, size) => {
                if let Some(last) = self.drag {
                    self.position = Some(self.bounds(size).position() + (p - last));
                    self.position = Some(self.bounds(size).position());
                    self.drag = Some(p);
                }
            }
        }
    }
    pub fn overlay<'a>(
        &self,
        size: Size,
        tools: &tools::Tools,
        controls: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let r = self.bounds(size);
        const PADDING: f32 = 10.;
        let grip = mouse_area(
            container(
                text(crate::i18n::choose(
                    "⠿  Переместить · F8 скрыть",
                    "⠿  Move · F8 hide",
                ))
                .size(12),
            )
            .center_x(Fill),
        )
        .interaction(mouse::Interaction::Grab);
        let grip = focus::grip(grip.into(), move |local| {
            message(Event::Start(
                r.position() + iced::Vector::new(local.x + PADDING, local.y + PADDING),
            ))
        });
        let base = container(iced::widget::space())
            .width(Fill)
            .height(Fill)
            .style(theme::card);
        let mut layers = stack![base];
        if let (Some(mode @ (Mode::Frosted | Mode::Lens)), Some(pic)) = (self.mode, &tools.preview)
        {
            let (image, _) =
                tools::placement(size, pic.width as f32, pic.height as f32, self.zoom());
            layers = layers.push(
                shader::Shader::new(Lens {
                    handle: pic.handle.clone(),
                    params: [
                        r.width,
                        r.height,
                        r.x - image.x,
                        r.y - image.y,
                        image.width,
                        image.height,
                        if mode == Mode::Lens { 1. } else { 0. },
                        0.,
                    ],
                })
                .width(Fill)
                .height(Fill),
            );
        }
        let panel = opaque(
            layers
                .push(column![grip, controls].spacing(4).padding(PADDING))
                .width(r.width)
                .height(r.height),
        );
        let placed = container(focus::visibility(panel, self.hidden))
            .padding(iced::Padding {
                left: r.x,
                top: r.y,
                ..Default::default()
            })
            .width(Fill)
            .height(Fill);
        let area = mouse_area(placed);
        if self.drag.is_some() {
            area.on_move(move |p| message(Event::Move(p, size)))
                .on_release(message(Event::Stop))
                .on_exit(message(Event::Stop))
                .into()
        } else {
            area.into()
        }
    }
}

#[derive(Clone, Debug)]
struct Lens {
    handle: Handle,
    params: [f32; 8],
}
impl shader::Program<Message> for Lens {
    type State = ();
    type Primitive = Self;
    fn draw(&self, _: &(), _: mouse::Cursor, _: Rectangle) -> Self {
        self.clone()
    }
}
struct Effect {
    pipeline: RenderPipeline,
    params: Buffer,
    binding: Option<(iced::advanced::image::Id, BindGroup)>,
}
struct Gpu(Option<Effect>);
// Scope only setup and preview replacement. A failed effect leaves the
// opaque themed card below the shader intact.
fn start_setup(device: &Device) {
    device.push_error_scope(ErrorFilter::OutOfMemory);
    device.push_error_scope(ErrorFilter::Internal);
    device.push_error_scope(ErrorFilter::Validation);
}
fn failed(device: &Device) -> bool {
    let mut failed = false;
    for _ in 0..3 {
        if let Some(error) = pollster::block_on(device.pop_error_scope()) {
            tracing::warn!(%error,"Tools material unavailable");
            failed = true;
        }
    }
    failed
}
impl shader::Pipeline for Gpu {
    fn new(device: &Device, _: &Queue, format: TextureFormat) -> Self {
        start_setup(device);
        let module = device.create_shader_module(include_wgsl!("material.wgsl"));
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Tools material"),
            layout: None,
            vertex: VertexState {
                module: &module,
                entry_point: None,
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(FragmentState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let params = device.create_buffer(&BufferDescriptor {
            label: None,
            size: 32,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if failed(device) {
            return Self(None);
        }
        Self(Some(Effect {
            pipeline,
            params,
            binding: None,
        }))
    }
}
impl shader::Primitive for Lens {
    type Pipeline = Gpu;
    fn prepare(
        &self,
        gpu: &mut Gpu,
        device: &Device,
        queue: &Queue,
        _: &Rectangle,
        _: &shader::Viewport,
    ) {
        let Some(effect) = &mut gpu.0 else { return };
        let Handle::Rgba {
            id,
            width,
            height,
            pixels,
        } = &self.handle
        else {
            effect.binding = None;
            return;
        };
        queue.write_buffer(
            &effect.params,
            0,
            &self.params.map(f32::to_ne_bytes).concat(),
        );
        if effect.binding.as_ref().is_some_and(|(key, _)| key == id) {
            return;
        }
        if (*width).max(*height) > device.limits().max_texture_dimension_2d {
            effect.binding = None;
            return;
        }
        let size = Extent3d {
            width: *width,
            height: *height,
            depth_or_array_layers: 1,
        };
        start_setup(device);
        let texture = device.create_texture(&TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            texture.as_image_copy(),
            pixels,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            size,
        );
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let group = device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &effect.pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: effect.params.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&sampler),
                },
            ],
        });
        if failed(device) {
            gpu.0 = None;
        } else {
            effect.binding = Some((*id, group));
        }
    }
    fn draw(&self, gpu: &Gpu, pass: &mut RenderPass<'_>) -> bool {
        if let Some(Effect {
            pipeline,
            binding: Some((_, group)),
            ..
        }) = &gpu.0
        {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::{
        renderer::Headless,
        widget::{operation::focusable, Id, Operation},
    };
    use iced_runtime::{user_interface, UserInterface};

    #[test]
    fn only_explicit_materials_enable_the_overlay() {
        for setting in [None, Some("unknown")] {
            assert_eq!(Panel::configured(setting, false).mode, None);
        }
        for (setting, mode) in [
            ("solid", Mode::Solid),
            ("frosted", Mode::Frosted),
            ("lens", Mode::Lens),
        ] {
            assert_eq!(Panel::configured(Some(setting), false).mode, Some(mode));
            assert_eq!(
                Panel::configured(Some(setting), true).mode,
                Some(Mode::Solid)
            );
        }
    }

    #[test]
    fn disabled_panel_leaves_function_keys_alone() {
        let mut panel = Panel::default();
        for key in [Named::F7, Named::F8] {
            assert!(!panel.key(&Key::Named(key)));
        }
        assert_eq!(panel.zoom(), 1.);
        assert!(!panel.hidden);
    }

    #[test]
    fn drag_and_resize_keep_the_entire_panel_inside_the_stage() {
        let mut panel = Panel::default();
        let size = Size::new(1200., 720.);
        panel.update(Event::Start(Point::ORIGIN));
        let before = panel.bounds(size);
        panel.update(Event::Move(Point::new(-395., 0.), size));
        assert_eq!(panel.bounds(size).x, before.x - 395.);
        panel.update(Event::Move(Point::new(3000., 3000.), size));
        panel.update(Event::Stop);
        for size in [size, Size::new(980., 488.), Size::new(295., 350.)] {
            let bounds = panel.bounds(size);
            assert_eq!(bounds.x + bounds.width, size.width);
            assert_eq!(bounds.y + bounds.height, size.height);
            assert!(bounds.x >= 0. && bounds.y >= 0.);
        }
    }

    #[test]
    fn zoom_preserves_preview_center_in_logical_coordinates() {
        for (width, height) in [(1400., 800.), (450., 800.)] {
            let stage = Size::new(980., 488.);
            let (full, _) = tools::placement(stage, width, height, 1.);
            let (small, _) = tools::placement(stage, width, height, 0.8);
            for scale in [1., 1.5] {
                assert!((small.center_x() * scale - stage.width * scale / 2.).abs() < 0.001);
                assert!((small.center_y() * scale - stage.height * scale / 2.).abs() < 0.001);
                assert!((small.width - full.width * 0.8).abs() < 0.001);
            }
        }
    }

    #[tokio::test]
    async fn hide_and_restore_preserve_control_focus() {
        struct Probe(bool);
        impl Operation for Probe {
            fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
                visit(self)
            }
            fn focusable(
                &mut self,
                id: Option<&Id>,
                _: Rectangle,
                state: &mut dyn focusable::Focusable,
            ) {
                if id == Some(&Id::new("ratio")) {
                    self.0 = state.is_focused();
                }
            }
        }
        let mut renderer =
            iced::Renderer::new(iced::Font::default(), theme::TEXT.into(), Some("tiny-skia"))
                .await
                .unwrap();
        let mut cache = user_interface::Cache::new();
        for (index, hidden) in [false, true, false].into_iter().enumerate() {
            let control =
                focus::button("ratio", message(Event::Stop), iced::widget::button("9:16"));
            let mut ui = UserInterface::build(
                focus::visibility(control, hidden),
                Size::new(324., 488.),
                cache,
                &mut renderer,
            );
            if index == 0 {
                ui.operate(&renderer, &mut focusable::focus(Id::new("ratio")));
            }
            let mut probe = Probe(false);
            ui.operate(&renderer, &mut probe);
            assert!(probe.0);
            cache = ui.into_cache();
        }
    }
    #[derive(Default)]
    struct LayoutProbe {
        owners: Vec<Option<Id>>,
        ratio: Rectangle,
        slider: Rectangle,
        viewport: Rectangle,
        offset: f32,
        ring: Rectangle,
    }
    impl Operation for LayoutProbe {
        fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
            visit(self)
        }
        fn scrollable(
            &mut self,
            _: Option<&Id>,
            bounds: Rectangle,
            _: Rectangle,
            translation: iced::Vector,
            _: &mut dyn iced::advanced::widget::operation::scrollable::Scrollable,
        ) {
            self.viewport = bounds;
            self.offset = translation.y;
        }
        fn focusable(
            &mut self,
            id: Option<&Id>,
            bounds: Rectangle,
            state: &mut dyn focusable::Focusable,
        ) {
            if id == Some(&Id::new("9:16")) {
                self.ratio = bounds;
            }
            if id == Some(&Id::new("Горизонт")) {
                self.slider = bounds;
            }
            if state.is_focused() {
                self.owners.push(id.cloned());
                self.ring = bounds.expand(4.);
            }
        }
    }

    #[tokio::test]
    async fn floating_editor_routes_pointer_cancel_clicks_and_tab_in_the_real_pane() {
        use iced::{advanced::clipboard, keyboard, Event as UiEvent};
        let mut renderer =
            iced::Renderer::new(iced::Font::default(), theme::TEXT.into(), Some("tiny-skia"))
                .await
                .unwrap();
        let size = Size::new(980., 488.);
        let tools = tools::Tools::default();
        let panel = Panel::configured(Some("solid"), false);
        let stage = focus::input(
            "crop-frame",
            container(iced::widget::space()).width(Fill).height(Fill),
            None,
            |_, _| Some(message(Event::Stop)),
        );
        let overlay = panel.overlay(size, &tools, tools.pane(0, 1, false, true));
        let mut ui = UserInterface::build(
            focus::editor(stack![stage, overlay].into()),
            size,
            user_interface::Cache::new(),
            &mut renderer,
        );
        let mut geometry = LayoutProbe::default();
        ui.operate(&renderer, &mut geometry);
        let press = UiEvent::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = UiEvent::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        let key = |named| {
            UiEvent::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(named),
                modified_key: Key::Named(named),
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::F8),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                repeat: false,
            })
        };
        let mut send = |events: &[UiEvent], point| {
            let mut messages = vec![];
            ui.update(
                events,
                mouse::Cursor::Available(point),
                &mut renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            messages
        };
        send(&[press.clone(), key(Named::F8)], geometry.slider.center());
        let position = Point::new(920., 330.);
        assert!(send(
            &[UiEvent::Mouse(mouse::Event::CursorMoved { position })],
            position
        )
        .is_empty());
        send(&[press.clone(), key(Named::F8)], geometry.ratio.center());
        assert!(send(std::slice::from_ref(&release), geometry.ratio.center()).is_empty());
        for point in [
            geometry.ratio.center(),
            Point::new(350., 200.),
            geometry.ratio.center(),
        ] {
            send(&[press.clone(), release.clone()], point);
        }
        assert!(send(&[key(Named::ArrowLeft)], geometry.ratio.center()).is_empty());
        let mut selected = LayoutProbe::default();
        ui.operate(&renderer, &mut selected);
        assert_eq!(selected.owners, [Some(Id::new("9:16"))]);
        for index in 1..=11 {
            traverse(&mut ui, &renderer, index != 11);
            let mut probe = LayoutProbe::default();
            ui.operate(&renderer, &mut probe);
            assert_eq!(probe.owners.len(), 1);
            if index >= 9 {
                let name = if index == 10 { "advanced" } else { "light" };
                assert_eq!(probe.owners, [Some(Id::new(name))]);
                let y = probe.ring.y - probe.offset;
                assert!(
                    y >= probe.viewport.y
                        && y + probe.ring.height <= probe.viewport.y + probe.viewport.height
                );
            }
        }
    }

    #[tokio::test]
    async fn wheel_keeps_the_owner_but_tab_reveals_its_neighbor_before_reset() {
        use crate::testing::{fake_ctx, PID};
        use iced::{advanced::clipboard, keyboard, Event as UiEvent};
        let (_root, ctx) = fake_ctx();
        let mut tools = tools::Tools::default();
        for msg in [
            tools::Msg::Toggle(tools::Group::Light),
            tools::Msg::Slider(0, 0.25),
        ] {
            let _ = tools.update(&ctx, PID, 3, 4, msg);
        }
        let mut renderer =
            iced::Renderer::new(iced::Font::default(), theme::TEXT.into(), Some("tiny-skia"))
                .await
                .unwrap();
        let size = Size::new(980., 488.);
        let panel = Panel::configured(Some("lens"), false);
        let controls = iced::widget::column![
            iced::widget::space().height(28),
            tools.pane(3, 4, false, true)
        ]
        .spacing(8);
        let mut ui = UserInterface::build(
            panel.overlay(size, &tools, controls.into()),
            size,
            user_interface::Cache::new(),
            &mut renderer,
        );
        ui.operate(&renderer, &mut focusable::focus(Id::new("auto-light")));
        let mut messages = vec![];
        for (from, to, forward) in [
            ("auto-light", "reset-light", true),
            ("reset-light", "auto-light", false),
            ("auto-light", "reset-light", true),
        ] {
            ui.update(
                &[UiEvent::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Lines { x: 0., y: 6. },
                })],
                mouse::Cursor::Available(Point::new(710., 240.)),
                &mut renderer,
                &mut clipboard::Null,
                &mut messages,
            );
            // A second operation must not undo the wheel while focus is unchanged.
            for _ in 0..2 {
                let mut probe = LayoutProbe::default();
                ui.operate(&renderer, &mut probe);
                assert_eq!(probe.owners, [Some(Id::new(from))]);
                assert_eq!(probe.offset, 0.);
                assert!(!probe.ring.is_within(&probe.viewport));
            }
            traverse(&mut ui, &renderer, forward);
            let mut probe = LayoutProbe::default();
            ui.operate(&renderer, &mut probe);
            assert_eq!(probe.owners, [Some(Id::new(to))]);
            let visible = probe.ring - iced::Vector::new(0., probe.offset);
            assert!(
                visible.is_within(&probe.viewport),
                "{visible:?} outside {:?}",
                probe.viewport
            );
            assert!(messages.is_empty());
            assert_eq!(tools.adj[0], 0.25);
        }
        ui.update(
            &[UiEvent::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Enter),
                modified_key: Key::Named(Named::Enter),
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Enter),
                location: keyboard::Location::Standard,
                modifiers: keyboard::Modifiers::empty(),
                text: None,
                repeat: false,
            })],
            mouse::Cursor::Unavailable,
            &mut renderer,
            &mut clipboard::Null,
            &mut messages,
        );
        drop(ui);
        assert!(matches!(
            messages.as_slice(),
            [Message::Photo(Msg::Tools(tools::Msg::ResetAdj))]
        ));
        let Some(Message::Photo(Msg::Tools(reset))) = messages.pop() else {
            unreachable!()
        };
        let _ = tools.update(&ctx, PID, 3, 4, reset);
        assert_eq!(tools.adj[0], 0.);
    }

    fn traverse(
        ui: &mut UserInterface<'_, Message, iced::Theme, iced::Renderer>,
        renderer: &iced::Renderer,
        forward: bool,
    ) {
        use iced::advanced::widget::operation::Outcome;
        let mut tab: Box<dyn Operation> = if forward {
            Box::new(focusable::focus_next())
        } else {
            Box::new(focusable::focus_previous())
        };
        ui.operate(renderer, &mut tab);
        while let Outcome::Chain(next) = tab.finish() {
            tab = next;
            ui.operate(renderer, &mut tab);
        }
    }

    #[tokio::test]
    async fn anonymous_fields_on_one_row_have_distinct_reveal_targets() {
        use iced::widget::{scrollable, text_input};
        let mut renderer =
            iced::Renderer::new(iced::Font::default(), theme::TEXT.into(), Some("tiny-skia"))
                .await
                .unwrap();
        let fields =
            iced::widget::row![text_input("first", ""), text_input("second", "")].spacing(10);
        let content = iced::widget::column![fields, iced::widget::space().height(200)].padding(8);
        let mut ui = UserInterface::build(
            focus::reveal_focus(scrollable(content).height(Fill).into()),
            Size::new(300., 100.),
            user_interface::Cache::new(),
            &mut renderer,
        );
        traverse(&mut ui, &renderer, true);
        ui.update(
            &[iced::Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x: 0., y: -6. },
            })],
            mouse::Cursor::Available(Point::new(100., 75.)),
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut vec![],
        );
        let mut first = LayoutProbe::default();
        ui.operate(&renderer, &mut first);
        assert_eq!(first.owners, [None]);
        assert!(first.offset > first.ring.height);
        traverse(&mut ui, &renderer, true);
        let mut second = LayoutProbe::default();
        ui.operate(&renderer, &mut second);
        assert_eq!(second.owners, [None]);
        assert!(second.ring.x > first.ring.x);
        assert!((second.ring - iced::Vector::new(0., second.offset)).is_within(&second.viewport));
    }
}
