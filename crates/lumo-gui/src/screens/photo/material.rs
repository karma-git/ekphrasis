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
    Start,
    Move(Point, Size),
    Stop,
}
#[derive(Default)]
pub(super) struct Panel {
    pub mode: Option<Mode>,
    position: Option<Point>,
    drag: Option<Option<Point>>,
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
            Event::Start => self.drag = Some(None),
            Event::Stop => self.drag = None,
            Event::Move(p, size) => {
                if let Some(previous) = self.drag {
                    if let Some(last) = previous {
                        self.position = Some(self.bounds(size).position() + (p - last));
                        self.position = Some(self.bounds(size).position());
                    }
                    self.drag = Some(Some(p))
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
        .interaction(mouse::Interaction::Grab)
        .on_press(message(Event::Start));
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
                .push(column![grip, controls].spacing(4).padding(10))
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
        panel.update(Event::Start);
        panel.update(Event::Move(Point::ORIGIN, size));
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
}
