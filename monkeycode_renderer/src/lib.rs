use std::collections::HashSet;
use std::fmt;

const GENERIC_MONOSPACE_FAMILY: &str = "monospace";

#[derive(Debug)]
pub enum RendererInitError {
    Surface(wgpu::CreateSurfaceError),
    Adapter(wgpu::RequestAdapterError),
    Device(wgpu::RequestDeviceError),
    UnsupportedSurface,
}

impl fmt::Display for RendererInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Surface(err) => write!(f, "failed to create wgpu surface: {err}"),
            Self::Adapter(err) => write!(f, "no compatible wgpu adapter found: {err}"),
            Self::Device(err) => write!(f, "failed to create wgpu device: {err}"),
            Self::UnsupportedSurface => write!(f, "wgpu adapter cannot present to this surface"),
        }
    }
}

impl std::error::Error for RendererInitError {}

pub struct Renderer<'window> {
    surface: wgpu::Surface<'window>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface_config: wgpu::SurfaceConfiguration,
    font_system: glyphon::FontSystem,
    swash_cache: glyphon::SwashCache,
    viewport: glyphon::Viewport,
    atlas: glyphon::TextAtlas,
    text_renderer: glyphon::TextRenderer,
    text_buffer: glyphon::Buffer,
    font_family: String,
    font_color: glyphon::Color,
    clear_color: wgpu::Color,
}

impl<'window> Renderer<'window> {
    pub fn new(
        window: &'window winit::window::Window,
        config: &monkeycode_config::Config,
    ) -> Result<Renderer<'window>, RendererInitError> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window)
            .map_err(RendererInitError::Surface)?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(RendererInitError::Adapter)?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("monkeycode_renderer device"),
            ..Default::default()
        }))
        .map_err(RendererInitError::Device)?;

        let mut surface_config = surface
            .get_default_config(&adapter, width, height)
            .ok_or(RendererInitError::UnsupportedSurface)?;

        let background_opacity = config.colors.background_opacity;
        let mut premultiplied_alpha = false;
        if background_opacity < 1.0 {
            let alpha_modes = surface.get_capabilities(&adapter).alpha_modes;
            if alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
                surface_config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
                premultiplied_alpha = true;
            } else if alpha_modes.contains(&wgpu::CompositeAlphaMode::PostMultiplied) {
                surface_config.alpha_mode = wgpu::CompositeAlphaMode::PostMultiplied;
            }
        }
        surface.configure(&device, &surface_config);

        let mut font_system = glyphon::FontSystem::new();
        let swash_cache = glyphon::SwashCache::new();
        let cache = glyphon::Cache::new(&device);
        let viewport = glyphon::Viewport::new(&device, &cache);
        let mut atlas = glyphon::TextAtlas::new(&device, &queue, &cache, surface_config.format);
        let text_renderer = glyphon::TextRenderer::new(
            &mut atlas,
            &device,
            wgpu::MultisampleState::default(),
            None,
        );

        let line_height = config.font_size * 1.25;
        let metrics = glyphon::Metrics::new(config.font_size, line_height);
        let text_buffer = glyphon::Buffer::new(&mut font_system, metrics);

        let fg = config.colors.foreground;
        let bg = config.colors.background;

        Ok(Renderer {
            surface,
            device,
            queue,
            surface_config,
            font_system,
            swash_cache,
            viewport,
            atlas,
            text_renderer,
            text_buffer,
            font_family: config.font_family.clone(),
            font_color: glyphon::Color::rgb(fg.r, fg.g, fg.b),
            clear_color: {
                let color_scale = if premultiplied_alpha {
                    background_opacity as f64
                } else {
                    1.0
                };
                wgpu::Color {
                    r: bg.r as f64 / 255.0 * color_scale,
                    g: bg.g as f64 / 255.0 * color_scale,
                    b: bg.b as f64 / 255.0 * color_scale,
                    a: background_opacity as f64,
                }
            },
        })
    }

    /// Reconfigures the wgpu surface to a new pixel size. Must be called on
    /// every window resize — without it, `render()` keeps presenting a
    /// frame sized to the *old* dimensions, which the compositor then
    /// stretches to fill the new window (visible as distorted/blurry text
    /// when the window is resized or maximized).
    pub fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if self.surface_config.width == width && self.surface_config.height == height {
            return;
        }
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.surface.configure(&self.device, &self.surface_config);
    }

    fn push_run(
        runs: &mut Vec<(usize, usize, monkeycode_vt::Rgb)>,
        start: usize,
        end: usize,
        fg: monkeycode_vt::Rgb,
    ) {
        if let Some(last) = runs.last_mut()
            && last.2 == fg
            && last.1 == start
        {
            last.1 = end;
            return;
        }
        runs.push((start, end, fg));
    }

    pub fn render(&mut self, cells: &[monkeycode_vt::Cell], rows: u16, cols: u16) {
        let rows = rows as usize;
        let cols = cols as usize;

        let mut text = String::with_capacity(rows * (cols + 1));
        let mut runs: Vec<(usize, usize, monkeycode_vt::Rgb)> = Vec::new();

        for row in 0..rows {
            let mut row_fg = monkeycode_vt::Rgb::default();
            for col in 0..cols {
                let idx = row * cols + col;
                let cell = cells.get(idx).copied().unwrap_or_default();
                let byte_start = text.len();
                text.push(cell.c);
                let byte_end = text.len();
                row_fg = cell.fg;
                Self::push_run(&mut runs, byte_start, byte_end, cell.fg);
            }
            if row + 1 < rows {
                let byte_start = text.len();
                text.push('\n');
                let byte_end = text.len();
                Self::push_run(&mut runs, byte_start, byte_end, row_fg);
            }
        }

        let base_attrs =
            glyphon::Attrs::new().family(Self::resolve_family(self.font_family.as_str()));
        let spans: Vec<(&str, glyphon::Attrs)> = runs
            .iter()
            .map(|(start, end, fg)| {
                (
                    &text[*start..*end],
                    base_attrs
                        .clone()
                        .color(glyphon::Color::rgb(fg.r, fg.g, fg.b)),
                )
            })
            .collect();

        self.text_buffer
            .set_rich_text(spans, &base_attrs, glyphon::Shaping::Basic, None);
        self.text_buffer
            .shape_until_scroll(&mut self.font_system, false);

        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            _ => return,
        };

        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        self.viewport.update(
            &self.queue,
            glyphon::Resolution {
                width: self.surface_config.width,
                height: self.surface_config.height,
            },
        );

        let text_area = glyphon::TextArea {
            buffer: &self.text_buffer,
            left: 0.0,
            top: 0.0,
            scale: 1.0,
            bounds: glyphon::TextBounds::default(),
            default_color: self.font_color,
            custom_glyphs: &[],
        };

        self.text_renderer
            .prepare(
                &self.device,
                &self.queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                [text_area],
                &mut self.swash_cache,
            )
            .expect("failed to prepare glyphon text");

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("monkeycode_renderer frame encoder"),
            });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("monkeycode_renderer frame pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(self.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .expect("failed to render glyphon text");
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(surface_texture);
        self.atlas.trim();
    }

    pub fn glyph_count_for_ascii_standalone(font_family: &str, font_size: f32) -> usize {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(font_size, font_size * 1.25);
        let mut buffer = glyphon::Buffer::new(&mut font_system, metrics);

        let text: String = (0x20u8..=0x7E).map(|b| b as char).collect();
        let attrs = glyphon::Attrs::new().family(Self::resolve_family(font_family));
        buffer.set_text(&text, &attrs, glyphon::Shaping::Basic, None);
        buffer.shape_until_scroll(&mut font_system, false);

        let mut glyphs = HashSet::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                let physical = glyph.physical((0.0, 0.0), 1.0);
                glyphs.insert(physical.cache_key);
            }
        }
        glyphs.len()
    }

    fn resolve_family(font_family: &str) -> glyphon::Family<'_> {
        if font_family == GENERIC_MONOSPACE_FAMILY {
            glyphon::Family::Monospace
        } else {
            glyphon::Family::Name(font_family)
        }
    }

    pub fn measured_glyph_widths(font_family: &str, font_size: f32, text: &str) -> Vec<f32> {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(font_size, font_size * 1.25);
        let mut buffer = glyphon::Buffer::new(&mut font_system, metrics);

        let attrs = glyphon::Attrs::new().family(Self::resolve_family(font_family));
        buffer.set_text(text, &attrs, glyphon::Shaping::Basic, None);
        buffer.shape_until_scroll(&mut font_system, false);

        let mut widths = Vec::new();
        for run in buffer.layout_runs() {
            for glyph in run.glyphs {
                widths.push(glyph.w);
            }
        }
        widths
    }

    pub fn measure_cell_size(font_family: &str, font_size: f32) -> (f32, f32) {
        let line_height = font_size * 1.25;
        let widths = Self::measured_glyph_widths(font_family, font_size, "M");
        let cell_width = widths
            .first()
            .copied()
            .filter(|w| *w > 0.0)
            .unwrap_or(font_size * 0.6);
        (cell_width, line_height)
    }
}
