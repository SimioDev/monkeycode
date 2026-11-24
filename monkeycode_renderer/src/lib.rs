use std::collections::HashMap;
use std::collections::HashSet;
use std::fmt;

const GENERIC_MONOSPACE_FAMILY: &str = "monospace";
const MENU_BORDER_THICKNESS_PX: f32 = 1.0;
const BELL_FLASH_COLOR: monkeycode_vt::Rgb = monkeycode_vt::Rgb {
    r: 0xff,
    g: 0xff,
    b: 0xff,
};
const BELL_FLASH_ALPHA: f32 = 0.35;
const EXTERNAL_INPUT_FLASH_COLOR: monkeycode_vt::Rgb = monkeycode_vt::Rgb {
    r: 0x9c,
    g: 0x27,
    b: 0xb0,
};
const AGENT_STATUS_IDLE_COLOR: monkeycode_vt::Rgb = monkeycode_vt::Rgb {
    r: 0x80,
    g: 0x80,
    b: 0x80,
};
const AGENT_STATUS_WORKING_COLOR: monkeycode_vt::Rgb = monkeycode_vt::Rgb {
    r: 0x42,
    g: 0x9e,
    b: 0xf5,
};
const AGENT_STATUS_DONE_COLOR: monkeycode_vt::Rgb = monkeycode_vt::Rgb {
    r: 0x4c,
    g: 0xaf,
    b: 0x50,
};
const AGENT_STATUS_BLOCKED_COLOR: monkeycode_vt::Rgb = monkeycode_vt::Rgb {
    r: 0xff,
    g: 0xc1,
    b: 0x07,
};
const AGENT_STATUS_ERROR_COLOR: monkeycode_vt::Rgb = monkeycode_vt::Rgb {
    r: 0xe5,
    g: 0x39,
    b: 0x35,
};
const AGENT_STATUS_INDICATOR_SIZE_PX: f32 = 8.0;
const AGENT_STATUS_INDICATOR_MARGIN_PX: f32 = 4.0;
fn agent_status_color(status: monkeycode_vt::AgentStatus) -> monkeycode_vt::Rgb {
    match status {
        monkeycode_vt::AgentStatus::Idle => AGENT_STATUS_IDLE_COLOR,
        monkeycode_vt::AgentStatus::Working => AGENT_STATUS_WORKING_COLOR,
        monkeycode_vt::AgentStatus::Done => AGENT_STATUS_DONE_COLOR,
        monkeycode_vt::AgentStatus::Blocked => AGENT_STATUS_BLOCKED_COLOR,
        monkeycode_vt::AgentStatus::Error => AGENT_STATUS_ERROR_COLOR,
    }
}

pub struct PanelView<'a> {
    pub pane_id: u64,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub cells: &'a [monkeycode_vt::Cell],
    pub rows: u16,
    pub cols: u16,
    pub cursor: Option<(u16, u16, monkeycode_vt::CursorShape)>,
    pub damage: monkeycode_vt::Damage,
    pub bell_flash: bool,
    pub external_input_flash: bool,
    pub focused: bool,
    pub agent_status: Option<monkeycode_vt::AgentStatus>,
}

pub struct TabBarView<'a> {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub new_tab_button_width: f32,
    pub close_button_width: f32,
    pub labels: &'a [&'a str],
    pub widths: &'a [f32],
    pub active: usize,
}

pub struct ContextMenuView<'a> {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub item_height: f32,
    pub items: &'a [&'a str],
    pub highlighted: Option<usize>,
    pub separator_before: Option<usize>,
}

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

#[derive(Clone)]
struct CachedGlyph {
    width: u16,
    height: u16,
    left: i32,
    top: i32,
    content_type: glyphon::ContentType,
    data: Vec<u8>,
}

const GLYPH_CACHE_CAPACITY: usize = 16384;

type GlyphCacheKey = (char, glyphon::Weight, glyphon::Style);

#[derive(Default)]
pub struct GlyphCache {
    by_char: HashMap<GlyphCacheKey, u16>,
    entries: Vec<Option<CachedGlyph>>,
    entry_chars: Vec<GlyphCacheKey>,
    last_used: Vec<u64>,
    tick: u64,
    evicted_this_pass: bool,
    fallback_families_by_char: HashMap<char, Vec<String>>,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct QuadInstance {
    ndc_offset: [f32; 2],
    ndc_size: [f32; 2],
    color: [f32; 4],
}

#[derive(Default, Clone)]
pub struct RowRender {
    bg: Vec<QuadInstance>,
    glyphs: Vec<glyphon::CustomGlyph>,
}

#[derive(Default, Clone)]
struct PanelCache {
    pane_id: Option<u64>,
    rows: Vec<RowRender>,
    grid_size: (u16, u16),
    rect: (f32, f32, f32, f32),
    prev_cursor: Option<(u16, u16, monkeycode_vt::CursorShape)>,
}

const QUAD_SHADER_SRC: &str = r#"
struct VertexInput {
    @location(0) corner: vec2<f32>,
};

struct InstanceInput {
    @location(1) ndc_offset: vec2<f32>,
    @location(2) ndc_size: vec2<f32>,
    @location(3) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(vert: VertexInput, inst: InstanceInput) -> VertexOutput {
    var out: VertexOutput;
    let pos = inst.ndc_offset + vert.corner * inst.ndc_size;
    out.position = vec4<f32>(pos, 0.0, 1.0);
    out.color = inst.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
"#;

const QUAD_VERTICES: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];

const DIVIDER_THICKNESS_PX: f32 = 2.0;
const DIVIDER_EPSILON_PX: f32 = 0.5;
pub const CONTENT_PADDING_PX: f32 = 4.0;
const FOCUS_BORDER_THICKNESS_PX: f32 = 2.0;

fn compute_dividers(
    panels: &[(f32, f32, f32, f32)],
    surface_width: f32,
    surface_height: f32,
) -> Vec<(f32, f32, f32, f32)> {
    let mut dividers = Vec::new();
    for &(x, y, width, height) in panels {
        let right = x + width;
        let bottom = y + height;
        if right < surface_width - DIVIDER_EPSILON_PX {
            dividers.push((right - DIVIDER_THICKNESS_PX / 2.0, y, DIVIDER_THICKNESS_PX, height));
        }
        if bottom < surface_height - DIVIDER_EPSILON_PX {
            dividers.push((x, bottom - DIVIDER_THICKNESS_PX / 2.0, width, DIVIDER_THICKNESS_PX));
        }
    }
    dividers
}

fn compute_focus_border_quads(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    thickness: f32,
) -> [(f32, f32, f32, f32); 4] {
    [
        (x, y, width, thickness),
        (x, y + height - thickness, width, thickness),
        (x, y, thickness, height),
        (x + width - thickness, y, thickness, height),
    ]
}

fn compute_focus_border_rects(
    panels: &[(f32, f32, f32, f32, bool)],
    thickness: f32,
) -> Vec<(f32, f32, f32, f32)> {
    if panels.len() <= 1 {
        return Vec::new();
    }
    panels
        .iter()
        .filter(|&&(_, _, _, _, focused)| focused)
        .flat_map(|&(x, y, width, height, _)| compute_focus_border_quads(x, y, width, height, thickness))
        .collect()
}

pub fn distribute_tab_widths(available_width: f32, label_widths: &[f32], min_width: f32) -> Vec<f32> {
    let count = label_widths.len();
    if count == 0 {
        return Vec::new();
    }
    let available_width = available_width.max(0.0);
    let min_width = min_width.max(0.0);
    if count == 1 {
        return vec![available_width];
    }

    let base: Vec<f32> = label_widths.iter().map(|&natural| natural.max(min_width)).collect();
    let total_base: f32 = base.iter().sum();

    if total_base >= available_width {
        let fair_share = (available_width / count as f32).max(min_width);
        let mut widths: Vec<f32> = base.iter().map(|&b| b.min(fair_share)).collect();

        let needs_more: Vec<usize> = (0..count).filter(|&i| base[i] >= fair_share).collect();
        if !needs_more.is_empty() {
            let used: f32 = widths.iter().sum();
            let slack = (available_width - used).max(0.0);
            let bonus = slack / needs_more.len() as f32;
            for &i in &needs_more {
                widths[i] = (widths[i] + bonus).min(base[i]);
            }
        }
        widths
    } else {
        let bonus = (available_width - total_base) / count as f32;
        base.iter().map(|&b| b + bonus).collect()
    }
}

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
    empty_buffer: glyphon::Buffer,
    metrics: glyphon::Metrics,
    font_family: String,
    font_color: glyphon::Color,
    clear_color: wgpu::Color,
    background_opacity: f32,
    premultiplied_alpha: bool,
    default_bg: monkeycode_vt::Rgb,
    default_fg: monkeycode_vt::Rgb,
    cell_width: f32,
    cell_height: f32,
    baseline: f32,
    font_size_logical: f32,
    scale_factor: f64,
    glyph_cache: GlyphCache,
    quad_pipeline: wgpu::RenderPipeline,
    quad_vertex_buffer: wgpu::Buffer,
    quad_instance_buffer: wgpu::Buffer,
    quad_instance_capacity: u64,
    panel_caches: Vec<PanelCache>,
    surface_size: (u32, u32),
    divider_color: monkeycode_vt::Rgb,
    focus_border_color: monkeycode_vt::Rgb,
    alpha_modes: Vec<wgpu::CompositeAlphaMode>,
    alpha_mode_basis_opaque: bool,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
}

impl<'window> Renderer<'window> {
    fn shade_color(c: egui::Color32, delta: i16) -> egui::Color32 {
        let adjust = |v: u8| -> u8 { (i16::from(v) + delta).clamp(0, 255) as u8 };
        egui::Color32::from_rgb(adjust(c.r()), adjust(c.g()), adjust(c.b()))
    }

    fn build_egui_style(config: &monkeycode_config::Config) -> egui::Style {
        let bg = egui::Color32::from_rgb(
            config.colors.background.r,
            config.colors.background.g,
            config.colors.background.b,
        );
        let fg = egui::Color32::from_rgb(
            config.colors.foreground.r,
            config.colors.foreground.g,
            config.colors.foreground.b,
        );
        let accent = egui::Color32::from_rgb(
            config.colors.focus_border_color.r,
            config.colors.focus_border_color.g,
            config.colors.focus_border_color.b,
        );

        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = bg;
        visuals.panel_fill = bg;
        visuals.extreme_bg_color = Self::shade_color(bg, -14);
        visuals.faint_bg_color = Self::shade_color(bg, 10);
        visuals.override_text_color = Some(fg);
        visuals.selection.bg_fill = accent.gamma_multiply(0.55);
        visuals.selection.stroke = egui::Stroke::new(1.0, fg);
        visuals.hyperlink_color = accent;
        visuals.window_corner_radius = egui::CornerRadius::same(10);
        visuals.menu_corner_radius = egui::CornerRadius::same(8);
        visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.open.corner_radius = egui::CornerRadius::same(6);
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, accent);
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, accent);

        let spacing = egui::Spacing {
            item_spacing: egui::vec2(10.0, 10.0),
            window_margin: egui::Margin::same(14),
            button_padding: egui::vec2(10.0, 6.0),
            indent: 18.0,
            ..Default::default()
        };

        egui::Style { visuals, spacing, ..Default::default() }
    }

    pub fn new(
        window: &'window winit::window::Window,
        config: &monkeycode_config::Config,
        scale_factor: f64,
    ) -> Result<Renderer<'window>, RendererInitError> {
        let scale_factor = Self::sanitize_scale_factor(scale_factor);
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

        let capabilities = surface.get_capabilities(&adapter);
        if let Some(format) = capabilities.formats.iter().copied().find(|f| !f.is_srgb()) {
            surface_config.format = format;
        }
        let alpha_modes = capabilities.alpha_modes.clone();

        let background_opacity = config.colors.background_opacity;
        let alpha_mode_basis_opaque = background_opacity >= 1.0;
        let mut premultiplied_alpha = false;
        if background_opacity < 1.0 {
            if capabilities
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
            {
                surface_config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
                premultiplied_alpha = true;
            } else if capabilities
                .alpha_modes
                .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
            {
                surface_config.alpha_mode = wgpu::CompositeAlphaMode::PostMultiplied;
            }
        }
        surface.configure(&device, &surface_config);

        let mut font_system = glyphon::FontSystem::new();
        let swash_cache = glyphon::SwashCache::new();
        let cache = glyphon::Cache::new(&device);
        let viewport = glyphon::Viewport::new(&device, &cache);
        let mut atlas = glyphon::TextAtlas::with_color_mode(
            &device,
            &queue,
            &cache,
            surface_config.format,
            glyphon::ColorMode::Web,
        );
        let text_renderer = glyphon::TextRenderer::new(
            &mut atlas,
            &device,
            wgpu::MultisampleState::default(),
            None,
        );

        let physical_font_size = Self::physical_font_size(config.font_size, scale_factor);
        let line_height = physical_font_size * 1.25;
        let metrics = glyphon::Metrics::new(physical_font_size, line_height);
        let empty_buffer = glyphon::Buffer::new(&mut font_system, metrics);

        let fg = config.colors.foreground;
        let bg = config.colors.background;

        let (cell_width, cell_height) =
            Self::measure_cell_size(config.font_family.as_str(), physical_font_size);
        let baseline =
            Self::measure_baseline(config.font_family.as_str(), &mut font_system, metrics);

        let quad_pipeline =
            Self::build_quad_pipeline(&device, surface_config.format, premultiplied_alpha);

        let quad_vertex_data: &[u8] = unsafe {
            std::slice::from_raw_parts(
                QUAD_VERTICES.as_ptr() as *const u8,
                std::mem::size_of_val(&QUAD_VERTICES),
            )
        };
        let quad_vertex_buffer = Self::create_init_buffer(
            &device,
            "monkeycode_renderer quad vertices",
            wgpu::BufferUsages::VERTEX,
            quad_vertex_data,
        );

        let initial_instance_capacity = 256u64 * std::mem::size_of::<QuadInstance>() as u64;
        let quad_instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("monkeycode_renderer bg instances"),
            size: initial_instance_capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let egui_ctx = egui::Context::default();
        let egui_style = Self::build_egui_style(config);
        egui_ctx.set_style_of(egui::Theme::Dark, egui_style.clone());
        egui_ctx.set_style_of(egui::Theme::Light, egui_style);
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            window,
            Some(scale_factor as f32),
            window.theme(),
            None,
        );
        let egui_renderer = egui_wgpu::Renderer::new(
            &device,
            surface_config.format,
            egui_wgpu::RendererOptions::default(),
        );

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
            empty_buffer,
            metrics,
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
            background_opacity,
            premultiplied_alpha,
            default_bg: bg,
            default_fg: fg,
            cell_width,
            cell_height,
            baseline,
            font_size_logical: config.font_size,
            scale_factor,
            glyph_cache: GlyphCache::default(),
            quad_pipeline,
            quad_vertex_buffer,
            quad_instance_buffer,
            quad_instance_capacity: initial_instance_capacity,
            panel_caches: Vec::new(),
            surface_size: (0, 0),
            divider_color: config.colors.divider_color,
            focus_border_color: config.colors.focus_border_color,
            alpha_modes,
            alpha_mode_basis_opaque,
            egui_ctx,
            egui_state,
            egui_renderer,
        })
    }

    fn build_quad_pipeline(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        premultiplied_alpha: bool,
    ) -> wgpu::RenderPipeline {
        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("monkeycode_renderer quad shader"),
            source: wgpu::ShaderSource::Wgsl(QUAD_SHADER_SRC.into()),
        });

        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("monkeycode_renderer quad pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &quad_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<[f32; 2]>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<QuadInstance>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![1 => Float32x2, 2 => Float32x2, 3 => Float32x4],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &quad_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(if premultiplied_alpha {
                        wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
                    } else {
                        wgpu::BlendState::ALPHA_BLENDING
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    }

    pub fn opacity_crosses_alpha_threshold(current_basis_opaque: bool, new_opacity: f32) -> bool {
        current_basis_opaque != (new_opacity >= 1.0)
    }

    fn reconfigure_alpha_mode(&mut self, new_opacity: f32) {
        let opaque = new_opacity >= 1.0;
        let mut premultiplied_alpha = false;
        if opaque {
            self.surface_config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
        } else if self.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
            self.surface_config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
            premultiplied_alpha = true;
        } else if self.alpha_modes.contains(&wgpu::CompositeAlphaMode::PostMultiplied) {
            self.surface_config.alpha_mode = wgpu::CompositeAlphaMode::PostMultiplied;
        } else {
            self.surface_config.alpha_mode = wgpu::CompositeAlphaMode::Opaque;
        }
        self.premultiplied_alpha = premultiplied_alpha;
        self.alpha_mode_basis_opaque = opaque;
        self.reconfigure();
        self.quad_pipeline =
            Self::build_quad_pipeline(&self.device, self.surface_config.format, premultiplied_alpha);
        self.panel_caches.clear();
    }

    pub fn egui_context(&self) -> egui::Context {
        self.egui_ctx.clone()
    }

    pub fn egui_on_window_event(
        &mut self,
        window: &winit::window::Window,
        event: &winit::event::WindowEvent,
    ) -> bool {
        self.egui_state.on_window_event(window, event).consumed
    }

    pub fn egui_take_input(&mut self, window: &winit::window::Window) -> egui::RawInput {
        self.egui_state.take_egui_input(window)
    }

    pub fn egui_handle_platform_output(
        &mut self,
        window: &winit::window::Window,
        output: egui::PlatformOutput,
    ) {
        self.egui_state.handle_platform_output(window, output);
    }

    /// Reconfigures the wgpu surface to a new pixel size. Must be called on
    /// every window resize — without it, `render()` keeps presenting a
    /// frame sized to the *old* dimensions, which the compositor then
    /// stretches to fill the new window (visible as distorted/blurry text
    /// when the window is resized or maximized).
    pub fn resize(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if Self::should_skip_resize((self.surface_config.width, self.surface_config.height), (width, height)) {
            return;
        }
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.reconfigure();
    }

    fn should_skip_resize(current: (u32, u32), requested: (u32, u32)) -> bool {
        current == requested
    }

    fn reconfigure(&mut self) {
        self.surface.configure(&self.device, &self.surface_config);
    }

    fn sanitize_scale_factor(scale_factor: f64) -> f64 {
        if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        }
    }

    pub fn physical_font_size(logical_font_size: f32, scale_factor: f64) -> f32 {
        let safe_scale = Self::sanitize_scale_factor(scale_factor);
        (logical_font_size as f64 * safe_scale) as f32
    }

    pub fn set_scale_factor(&mut self, scale_factor: f64) {
        let scale_factor = Self::sanitize_scale_factor(scale_factor);
        if scale_factor == self.scale_factor {
            return;
        }
        self.scale_factor = scale_factor;
        self.recompute_font_metrics();
    }

    pub fn set_font_size(&mut self, font_size: f32) {
        if font_size == self.font_size_logical {
            return;
        }
        self.font_size_logical = font_size;
        self.recompute_font_metrics();
    }

    fn recompute_font_metrics(&mut self) {
        let physical_font_size =
            Self::physical_font_size(self.font_size_logical, self.scale_factor);
        let line_height = physical_font_size * 1.25;
        self.metrics = glyphon::Metrics::new(physical_font_size, line_height);
        self.empty_buffer.set_metrics(self.metrics);

        let (cell_width, cell_height) =
            Self::measure_cell_size(self.font_family.as_str(), physical_font_size);
        self.cell_width = cell_width;
        self.cell_height = cell_height;
        self.baseline =
            Self::measure_baseline(self.font_family.as_str(), &mut self.font_system, self.metrics);

        self.glyph_cache = GlyphCache::default();
        self.panel_caches.clear();
    }

    pub fn set_colors(
        &mut self,
        foreground: monkeycode_vt::Rgb,
        background: monkeycode_vt::Rgb,
        background_opacity: f32,
        divider_color: monkeycode_vt::Rgb,
        focus_border_color: monkeycode_vt::Rgb,
    ) {
        self.font_color = glyphon::Color::rgb(foreground.r, foreground.g, foreground.b);
        self.default_bg = background;
        self.divider_color = divider_color;
        self.focus_border_color = focus_border_color;

        if Self::opacity_crosses_alpha_threshold(self.alpha_mode_basis_opaque, background_opacity) {
            self.reconfigure_alpha_mode(background_opacity);
        }
        self.background_opacity = background_opacity;

        let color_scale = if self.premultiplied_alpha {
            background_opacity as f64
        } else {
            1.0
        };
        self.clear_color = wgpu::Color {
            r: background.r as f64 / 255.0 * color_scale,
            g: background.g as f64 / 255.0 * color_scale,
            b: background.b as f64 / 255.0 * color_scale,
            a: background_opacity as f64,
        };
        self.panel_caches.clear();
    }

    fn create_init_buffer(
        device: &wgpu::Device,
        label: &str,
        usage: wgpu::BufferUsages,
        data: &[u8],
    ) -> wgpu::Buffer {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: data.len() as u64,
            usage: usage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        buffer
            .slice(..)
            .get_mapped_range_mut()
            .expect("mapped buffer range should be available right after creation")
            .copy_from_slice(data);
        buffer.unmap();
        buffer
    }

    fn pixel_rect_to_ndc(
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        surface_w: f32,
        surface_h: f32,
    ) -> ([f32; 2], [f32; 2]) {
        let ndc_x0 = (x / surface_w) * 2.0 - 1.0;
        let ndc_x1 = ((x + w) / surface_w) * 2.0 - 1.0;
        let ndc_y_top = 1.0 - (y / surface_h) * 2.0;
        let ndc_y_bottom = 1.0 - ((y + h) / surface_h) * 2.0;
        (
            [ndc_x0, ndc_y_top],
            [ndc_x1 - ndc_x0, ndc_y_bottom - ndc_y_top],
        )
    }

    fn shade_rgb(rgb: monkeycode_vt::Rgb, delta: i16) -> monkeycode_vt::Rgb {
        let adjust = |v: u8| -> u8 { (i16::from(v) + delta).clamp(0, 255) as u8 };
        monkeycode_vt::Rgb { r: adjust(rgb.r), g: adjust(rgb.g), b: adjust(rgb.b) }
    }

    fn blend_rgb(base: monkeycode_vt::Rgb, accent: monkeycode_vt::Rgb, accent_weight: f32) -> monkeycode_vt::Rgb {
        let weight = accent_weight.clamp(0.0, 1.0);
        let mix = |b: u8, a: u8| -> u8 {
            (b as f32 * (1.0 - weight) + a as f32 * weight).round().clamp(0.0, 255.0) as u8
        };
        monkeycode_vt::Rgb {
            r: mix(base.r, accent.r),
            g: mix(base.g, accent.g),
            b: mix(base.b, accent.b),
        }
    }

    fn rgb_to_color(rgb: monkeycode_vt::Rgb, alpha: f32, premultiply: bool) -> [f32; 4] {
        let scale = if premultiply { alpha } else { 1.0 };
        [
            rgb.r as f32 / 255.0 * scale,
            rgb.g as f32 / 255.0 * scale,
            rgb.b as f32 / 255.0 * scale,
            alpha,
        ]
    }

    const DIM_FACTOR: f32 = 0.6;

    fn dim_color(rgb: monkeycode_vt::Rgb) -> monkeycode_vt::Rgb {
        monkeycode_vt::Rgb {
            r: (rgb.r as f32 * Self::DIM_FACTOR) as u8,
            g: (rgb.g as f32 * Self::DIM_FACTOR) as u8,
            b: (rgb.b as f32 * Self::DIM_FACTOR) as u8,
        }
    }

    fn box_drawing_alpha(c: char) -> f32 {
        match c {
            '\u{2591}' => 0.25,
            '\u{2592}' => 0.5,
            '\u{2593}' => 0.75,
            _ => 1.0,
        }
    }

    fn box_drawing_quads(c: char, cell_width: f32, cell_height: f32) -> Option<Vec<(f32, f32, f32, f32)>> {
        let stroke = (cell_width.min(cell_height) * 0.14).max(1.0);
        let half_stroke = stroke / 2.0;
        let cx = cell_width / 2.0;
        let cy = cell_height / 2.0;

        let h_full = (0.0, cy - half_stroke, cell_width, stroke);
        let v_full = (cx - half_stroke, 0.0, stroke, cell_height);
        let h_right = (cx, cy - half_stroke, cell_width - cx, stroke);
        let h_left = (0.0, cy - half_stroke, cx, stroke);
        let v_down = (cx - half_stroke, cy, stroke, cell_height - cy);
        let v_up = (cx - half_stroke, 0.0, stroke, cy);

        let ul = (0.0, 0.0, cx, cy);
        let ur = (cx, 0.0, cell_width - cx, cy);
        let ll = (0.0, cy, cx, cell_height - cy);
        let lr = (cx, cy, cell_width - cx, cell_height - cy);

        let double_gap = stroke * 1.2;
        let double_thin = (stroke * 0.6).max(1.0);
        let dh_top_y = cy - double_gap / 2.0 - double_thin;
        let dh_bot_y = cy + double_gap / 2.0;
        let dh_full = vec![(0.0, dh_top_y, cell_width, double_thin), (0.0, dh_bot_y, cell_width, double_thin)];
        let dh_left =
            vec![(0.0, dh_top_y, cx, double_thin), (0.0, dh_bot_y, cx, double_thin)];
        let dh_right = vec![
            (cx, dh_top_y, cell_width - cx, double_thin),
            (cx, dh_bot_y, cell_width - cx, double_thin),
        ];
        let dv_left_x = cx - double_gap / 2.0 - double_thin;
        let dv_right_x = cx + double_gap / 2.0;
        let dv_full = vec![
            (dv_left_x, 0.0, double_thin, cell_height),
            (dv_right_x, 0.0, double_thin, cell_height),
        ];
        let dv_up =
            vec![(dv_left_x, 0.0, double_thin, cy), (dv_right_x, 0.0, double_thin, cy)];
        let dv_down = vec![
            (dv_left_x, cy, double_thin, cell_height - cy),
            (dv_right_x, cy, double_thin, cell_height - cy),
        ];

        Some(match c {
            '\u{2500}' | '\u{2501}' => vec![h_full],
            '\u{2502}' | '\u{2503}' => vec![v_full],
            '\u{250C}' | '\u{250F}' | '\u{256D}' => vec![h_right, v_down],
            '\u{2510}' | '\u{2513}' | '\u{256E}' => vec![h_left, v_down],
            '\u{2514}' | '\u{2517}' | '\u{2570}' => vec![h_right, v_up],
            '\u{2518}' | '\u{251B}' | '\u{256F}' => vec![h_left, v_up],
            '\u{251C}' | '\u{2523}' => vec![v_full, h_right],
            '\u{2524}' | '\u{252B}' => vec![v_full, h_left],
            '\u{252C}' | '\u{2533}' => vec![h_full, v_down],
            '\u{2534}' | '\u{253B}' => vec![h_full, v_up],
            '\u{253C}' | '\u{254B}' => vec![h_full, v_full],
            '\u{2550}' => dh_full,
            '\u{2551}' => dv_full,
            '\u{2552}' => [vec![v_down], dh_right].concat(),
            '\u{2553}' => [vec![h_right], dv_down].concat(),
            '\u{2554}' => [dv_down, dh_right].concat(),
            '\u{2555}' => [vec![v_down], dh_left].concat(),
            '\u{2556}' => [vec![h_left], dv_down].concat(),
            '\u{2557}' => [dv_down, dh_left].concat(),
            '\u{2558}' => [vec![v_up], dh_right].concat(),
            '\u{2559}' => [vec![h_right], dv_up].concat(),
            '\u{255A}' => [dv_up, dh_right].concat(),
            '\u{255B}' => [vec![v_up], dh_left].concat(),
            '\u{255C}' => [vec![h_left], dv_up].concat(),
            '\u{255D}' => [dv_up, dh_left].concat(),
            '\u{255E}' => [vec![v_full], dh_right].concat(),
            '\u{255F}' => [vec![h_right], dv_full].concat(),
            '\u{2560}' => [dv_full, dh_right].concat(),
            '\u{2561}' => [vec![v_full], dh_left].concat(),
            '\u{2562}' => [vec![h_left], dv_full].concat(),
            '\u{2563}' => [dv_full, dh_left].concat(),
            '\u{2564}' => [vec![v_down], dh_full].concat(),
            '\u{2565}' => [vec![h_full], dv_down].concat(),
            '\u{2566}' => [dv_down, dh_full].concat(),
            '\u{2567}' => [vec![v_up], dh_full].concat(),
            '\u{2568}' => [vec![h_full], dv_up].concat(),
            '\u{2569}' => [dv_up, dh_full].concat(),
            '\u{256A}' => [vec![v_full], dh_full].concat(),
            '\u{256B}' => [vec![h_full], dv_full].concat(),
            '\u{256C}' => [dv_full, dh_full].concat(),
            '\u{2580}' => vec![(0.0, 0.0, cell_width, cy)],
            '\u{2581}'..='\u{2588}' => {
                let eighths = (c as u32 - 0x2580) as f32;
                let height = cell_height * eighths / 8.0;
                vec![(0.0, cell_height - height, cell_width, height)]
            }
            '\u{2589}'..='\u{258F}' => {
                let eighths = 8.0 - (c as u32 - 0x2588) as f32;
                vec![(0.0, 0.0, cell_width * eighths / 8.0, cell_height)]
            }
            '\u{2590}' => vec![(cell_width / 2.0, 0.0, cell_width / 2.0, cell_height)],
            '\u{2591}' | '\u{2592}' | '\u{2593}' => vec![(0.0, 0.0, cell_width, cell_height)],
            '\u{2594}' => vec![(0.0, 0.0, cell_width, cell_height / 8.0)],
            '\u{2595}' => vec![(cell_width * 7.0 / 8.0, 0.0, cell_width / 8.0, cell_height)],
            '\u{2596}' => vec![ll],
            '\u{2597}' => vec![lr],
            '\u{2598}' => vec![ul],
            '\u{2599}' => vec![ul, ll, lr],
            '\u{259A}' => vec![ul, lr],
            '\u{259B}' => vec![ul, ur, ll],
            '\u{259C}' => vec![ul, ur, lr],
            '\u{259D}' => vec![ur],
            '\u{259E}' => vec![ur, ll],
            '\u{259F}' => vec![ur, ll, lr],
            _ => return None,
        })
    }

    fn rasterize_char_at(
        c: char,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
    ) -> Option<CachedGlyph> {
        let mut buffer = glyphon::Buffer::new(font_system, metrics);
        let mut char_buf = [0u8; 4];
        let text: &str = c.encode_utf8(&mut char_buf);
        buffer.set_text(text, attrs, glyphon::Shaping::Basic, None);
        buffer.shape_until_scroll(font_system, false);

        let cache_key = {
            let run = buffer.layout_runs().next()?;
            let glyph = run.glyphs.first()?;
            if glyph.glyph_id == 0 {
                return None;
            }
            glyph.physical((0.0, 0.0), 1.0).cache_key
        };

        let image = swash_cache.get_image_uncached(font_system, cache_key)?;
        if image.placement.width == 0 || image.placement.height == 0 {
            return None;
        }

        let content_type = match image.content {
            glyphon::SwashContent::Color => glyphon::ContentType::Color,
            glyphon::SwashContent::Mask | glyphon::SwashContent::SubpixelMask => {
                glyphon::ContentType::Mask
            }
        };

        Some(CachedGlyph {
            width: image.placement.width as u16,
            height: image.placement.height as u16,
            left: image.placement.left,
            top: image.placement.top,
            content_type,
            data: image.data,
        })
    }

    const MIN_FALLBACK_FONT_SIZE_PX: f32 = 4.0;

    fn rasterize_char(
        c: char,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        max_width: f32,
        max_height: f32,
    ) -> Option<CachedGlyph> {
        let glyph = Self::rasterize_char_at(c, font_system, swash_cache, metrics, attrs)?;
        if max_width <= 0.0 || max_height <= 0.0 {
            return Some(glyph);
        }
        let natural_width = glyph.width as f32;
        let natural_height = glyph.height as f32;
        if natural_width <= max_width && natural_height <= max_height {
            return Some(glyph);
        }

        let scale = (max_width / natural_width).min(max_height / natural_height);
        let shrunk_font_size = (metrics.font_size * scale).max(Self::MIN_FALLBACK_FONT_SIZE_PX);
        let shrunk_line_height =
            (metrics.line_height * scale).max(Self::MIN_FALLBACK_FONT_SIZE_PX);
        let shrunk_metrics = glyphon::Metrics::new(shrunk_font_size, shrunk_line_height);
        Self::rasterize_char_at(c, font_system, swash_cache, shrunk_metrics, attrs)
            .or(Some(glyph))
    }

    fn face_has_char(db: &glyphon::fontdb::Database, face_id: glyphon::fontdb::ID, c: char) -> bool {
        db.with_face_data(face_id, |data, face_index| {
            ttf_parser::Face::parse(data, face_index)
                .ok()
                .and_then(|face| face.glyph_index(c))
                .is_some()
        })
        .unwrap_or(false)
    }

    fn find_fallback_families_for_char(db: &glyphon::fontdb::Database, c: char) -> Vec<String> {
        let mut names: Vec<String> = db
            .faces()
            .filter(|face| Self::face_has_char(db, face.id, c))
            .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    #[allow(clippy::too_many_arguments)]
    fn glyph_id_for_char(
        glyph_cache: &mut GlyphCache,
        c: char,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        max_width: f32,
        max_height: f32,
    ) -> Option<u16> {
        glyph_cache.tick += 1;
        let tick = glyph_cache.tick;
        let key: GlyphCacheKey = (c, attrs.weight, attrs.style);

        if let Some(&id) = glyph_cache.by_char.get(&key) {
            glyph_cache.last_used[id as usize] = tick;
            return glyph_cache
                .entries
                .get(id as usize)
                .and_then(|entry| entry.as_ref())
                .map(|_| id);
        }

        let mut rasterized =
            Self::rasterize_char(c, font_system, swash_cache, metrics, attrs, max_width, max_height);

        if rasterized.is_none() {
            let families = glyph_cache
                .fallback_families_by_char
                .entry(c)
                .or_insert_with(|| Self::find_fallback_families_for_char(font_system.db(), c))
                .clone();
            for family_name in &families {
                let fallback_attrs = glyphon::Attrs::new()
                    .family(glyphon::Family::Name(family_name.as_str()))
                    .weight(attrs.weight)
                    .style(attrs.style);
                rasterized = Self::rasterize_char(
                    c,
                    font_system,
                    swash_cache,
                    metrics,
                    &fallback_attrs,
                    max_width,
                    max_height,
                );
                if rasterized.is_some() {
                    break;
                }
            }
        }

        let has_glyph = rasterized.is_some();

        let id = if glyph_cache.entries.len() < GLYPH_CACHE_CAPACITY {
            let id = glyph_cache.entries.len() as u16;
            glyph_cache.entries.push(rasterized);
            glyph_cache.entry_chars.push(key);
            glyph_cache.last_used.push(tick);
            id
        } else {
            let evict_id = glyph_cache
                .last_used
                .iter()
                .enumerate()
                .min_by_key(|&(_, &used)| used)
                .map(|(idx, _)| idx as u16)
                .unwrap_or(0);
            if let Some(evicted_key) = glyph_cache.entry_chars.get(evict_id as usize).copied() {
                glyph_cache.by_char.remove(&evicted_key);
            }
            glyph_cache.entries[evict_id as usize] = rasterized;
            glyph_cache.entry_chars[evict_id as usize] = key;
            glyph_cache.last_used[evict_id as usize] = tick;
            glyph_cache.evicted_this_pass = true;
            evict_id
        };

        glyph_cache.by_char.insert(key, id);
        has_glyph.then_some(id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build_row(
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cells: &[monkeycode_vt::Cell],
        row: usize,
        cols: usize,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        default_bg: monkeycode_vt::Rgb,
        background_opacity: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
        cursor: Option<(usize, monkeycode_vt::CursorShape)>,
        origin_x: f32,
        origin_y: f32,
    ) -> RowRender {
        let mut row_render = RowRender::default();

        for col in 0..cols {
            let idx = row * cols + col;
            let cell = cells.get(idx).copied().unwrap_or_default();
            let cursor_shape_here = cursor.and_then(|(c, shape)| (c == col).then_some(shape));
            let is_block_cursor = cursor_shape_here == Some(monkeycode_vt::CursorShape::Block);
            let source_fg = if cell.dim {
                Self::dim_color(cell.fg)
            } else {
                cell.fg
            };
            let (fg, bg) = if cell.inverse != is_block_cursor {
                (cell.bg, source_fg)
            } else {
                (source_fg, cell.bg)
            };
            let (fg, bg) = if cell.selected && !is_block_cursor {
                (bg, fg)
            } else {
                (fg, bg)
            };

            let x = origin_x + col as f32 * cell_width;
            let y = origin_y + row as f32 * cell_height;

            if is_block_cursor || cell.selected || bg != default_bg {
                let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                    x,
                    y,
                    cell_width,
                    cell_height,
                    surface_width,
                    surface_height,
                );
                row_render.bg.push(QuadInstance {
                    ndc_offset,
                    ndc_size,
                    color: Self::rgb_to_color(bg, background_opacity, premultiplied_alpha),
                });
            }

            if cell.underline && !cell.hidden {
                let underline_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
                let underline_y = y + cell_height - underline_thickness;
                let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                    x,
                    underline_y,
                    cell_width,
                    underline_thickness,
                    surface_width,
                    surface_height,
                );
                row_render.bg.push(QuadInstance {
                    ndc_offset,
                    ndc_size,
                    color: Self::rgb_to_color(fg, 1.0, premultiplied_alpha),
                });
            }

            if cell.strikeout && !cell.hidden {
                let strikeout_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
                let strikeout_y = y + (cell_height - strikeout_thickness) / 2.0;
                let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                    x,
                    strikeout_y,
                    cell_width,
                    strikeout_thickness,
                    surface_width,
                    surface_height,
                );
                row_render.bg.push(QuadInstance {
                    ndc_offset,
                    ndc_size,
                    color: Self::rgb_to_color(fg, 1.0, premultiplied_alpha),
                });
            }

            match cursor_shape_here {
                Some(monkeycode_vt::CursorShape::Beam) => {
                    let beam_width = (cell_width / 8.0).max(1.0).min(cell_width);
                    let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                        x,
                        y,
                        beam_width,
                        cell_height,
                        surface_width,
                        surface_height,
                    );
                    row_render.bg.push(QuadInstance {
                        ndc_offset,
                        ndc_size,
                        color: Self::rgb_to_color(source_fg, 1.0, premultiplied_alpha),
                    });
                }
                Some(monkeycode_vt::CursorShape::Underline) => {
                    let cursor_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
                    let cursor_y = y + cell_height - cursor_thickness;
                    let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                        x,
                        cursor_y,
                        cell_width,
                        cursor_thickness,
                        surface_width,
                        surface_height,
                    );
                    row_render.bg.push(QuadInstance {
                        ndc_offset,
                        ndc_size,
                        color: Self::rgb_to_color(source_fg, 1.0, premultiplied_alpha),
                    });
                }
                Some(monkeycode_vt::CursorShape::Block) | None => {}
            }

            if cell.wide_spacer || cell.hidden || cell.c == ' ' {
                continue;
            }

            let styled_attrs;
            let cell_attrs: &glyphon::Attrs = if cell.bold || cell.italic {
                let mut built = attrs.clone();
                if cell.bold {
                    built = built.weight(glyphon::Weight::BOLD);
                }
                if cell.italic {
                    built = built.style(glyphon::Style::Italic);
                }
                styled_attrs = built;
                &styled_attrs
            } else {
                attrs
            };

            if let Some(quads) = Self::box_drawing_quads(cell.c, cell_width, cell_height) {
                let alpha = Self::box_drawing_alpha(cell.c);
                for (qx, qy, qw, qh) in quads {
                    let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                        x + qx,
                        y + qy,
                        qw,
                        qh,
                        surface_width,
                        surface_height,
                    );
                    row_render.bg.push(QuadInstance {
                        ndc_offset,
                        ndc_size,
                        color: Self::rgb_to_color(fg, alpha, premultiplied_alpha),
                    });
                }
                continue;
            }

            let available_width = if cells.get(idx + 1).is_some_and(|next| next.wide_spacer) {
                cell_width * 2.0
            } else {
                cell_width
            };

            if let Some(id) = Self::glyph_id_for_char(
                glyph_cache,
                cell.c,
                font_system,
                swash_cache,
                metrics,
                cell_attrs,
                available_width,
                cell_height,
            ) && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
            {
                let pen_x = x;
                let pen_y_baseline = y + baseline;
                row_render.glyphs.push(glyphon::CustomGlyph {
                    id,
                    left: pen_x + entry.left as f32,
                    top: pen_y_baseline - entry.top as f32,
                    width: entry.width as f32,
                    height: entry.height as f32,
                    color: Some(glyphon::Color::rgb(fg.r, fg.g, fg.b)),
                    snap_to_physical_pixel: true,
                    metadata: 0,
                });
            }
        }

        row_render
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn build_context_menu_render(
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
        default_bg: monkeycode_vt::Rgb,
        default_fg: monkeycode_vt::Rgb,
        accent: monkeycode_vt::Rgb,
        menu: &ContextMenuView<'_>,
    ) -> (Vec<QuadInstance>, Vec<glyphon::CustomGlyph>) {
        let mut bg = Vec::new();
        let mut glyphs = Vec::new();

        if menu.items.is_empty() || menu.item_height <= 0.0 || menu.width <= 0.0 {
            return (bg, glyphs);
        }

        let menu_background = Self::shade_rgb(default_bg, 10);
        let menu_border = Self::shade_rgb(default_bg, -20);
        let highlight_background = Self::blend_rgb(menu_background, accent, 0.3);

        let total_height = menu.item_height * menu.items.len() as f32;
        let (border_offset, border_size) =
            Self::pixel_rect_to_ndc(menu.x, menu.y, menu.width, total_height, surface_width, surface_height);
        bg.push(QuadInstance {
            ndc_offset: border_offset,
            ndc_size: border_size,
            color: Self::rgb_to_color(menu_border, 1.0, premultiplied_alpha),
        });

        let inner_x = menu.x + MENU_BORDER_THICKNESS_PX;
        let inner_y = menu.y + MENU_BORDER_THICKNESS_PX;
        let inner_width = (menu.width - MENU_BORDER_THICKNESS_PX * 2.0).max(0.0);
        let inner_height = (total_height - MENU_BORDER_THICKNESS_PX * 2.0).max(0.0);
        let (menu_offset, menu_size) =
            Self::pixel_rect_to_ndc(inner_x, inner_y, inner_width, inner_height, surface_width, surface_height);
        bg.push(QuadInstance {
            ndc_offset: menu_offset,
            ndc_size: menu_size,
            color: Self::rgb_to_color(menu_background, 1.0, premultiplied_alpha),
        });

        let text_padding = cell_width * 0.75;

        for (i, label) in menu.items.iter().enumerate() {
            let item_y = menu.y + menu.item_height * i as f32;

            if menu.highlighted == Some(i) {
                let (item_offset, item_size) = Self::pixel_rect_to_ndc(
                    menu.x,
                    item_y,
                    menu.width,
                    menu.item_height,
                    surface_width,
                    surface_height,
                );
                bg.push(QuadInstance {
                    ndc_offset: item_offset,
                    ndc_size: item_size,
                    color: Self::rgb_to_color(highlight_background, 1.0, premultiplied_alpha),
                });
            }

            if menu.separator_before == Some(i) && i > 0 {
                let (sep_offset, sep_size) = Self::pixel_rect_to_ndc(
                    menu.x,
                    item_y - DIVIDER_THICKNESS_PX / 2.0,
                    menu.width,
                    DIVIDER_THICKNESS_PX,
                    surface_width,
                    surface_height,
                );
                bg.push(QuadInstance {
                    ndc_offset: sep_offset,
                    ndc_size: sep_size,
                    color: Self::rgb_to_color(menu_border, 1.0, premultiplied_alpha),
                });
            }

            let text_top = item_y + (menu.item_height - cell_height).max(0.0) / 2.0;
            let pen_y_baseline = text_top + baseline;
            let mut pen_x = menu.x + text_padding;

            for c in label.chars() {
                if let Some(id) = Self::glyph_id_for_char(glyph_cache, c, font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
                    && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
                {
                    glyphs.push(glyphon::CustomGlyph {
                        id,
                        left: pen_x + entry.left as f32,
                        top: pen_y_baseline - entry.top as f32,
                        width: entry.width as f32,
                        height: entry.height as f32,
                        color: Some(glyphon::Color::rgb(default_fg.r, default_fg.g, default_fg.b)),
                        snap_to_physical_pixel: true,
                        metadata: 0,
                    });
                }
                pen_x += cell_width;
            }
        }

        (bg, glyphs)
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn build_tab_bar_render(
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
        default_bg: monkeycode_vt::Rgb,
        default_fg: monkeycode_vt::Rgb,
        accent: monkeycode_vt::Rgb,
        tab_bar: &TabBarView<'_>,
    ) -> (Vec<QuadInstance>, Vec<glyphon::CustomGlyph>) {
        let mut bg = Vec::new();
        let mut glyphs = Vec::new();

        if tab_bar.width <= 0.0 || tab_bar.height <= 0.0 {
            return (bg, glyphs);
        }

        let bar_background = Self::shade_rgb(default_bg, -8);
        let button_background = Self::shade_rgb(default_bg, -16);
        let active_tab_background = Self::blend_rgb(default_bg, accent, 0.3);

        let (strip_offset, strip_size) = Self::pixel_rect_to_ndc(
            tab_bar.x,
            tab_bar.y,
            tab_bar.width,
            tab_bar.height,
            surface_width,
            surface_height,
        );
        bg.push(QuadInstance {
            ndc_offset: strip_offset,
            ndc_size: strip_size,
            color: Self::rgb_to_color(bar_background, 1.0, premultiplied_alpha),
        });

        let button_width = tab_bar.new_tab_button_width.max(0.0);
        if button_width > 0.0 {
            let (button_offset, button_size) = Self::pixel_rect_to_ndc(
                tab_bar.x,
                tab_bar.y,
                button_width,
                tab_bar.height,
                surface_width,
                surface_height,
            );
            bg.push(QuadInstance {
                ndc_offset: button_offset,
                ndc_size: button_size,
                color: Self::rgb_to_color(button_background, 1.0, premultiplied_alpha),
            });

            let text_top = tab_bar.y + (tab_bar.height - cell_height).max(0.0) / 2.0;
            let pen_y_baseline = text_top + baseline;
            let pen_x = tab_bar.x + (button_width - cell_width).max(0.0) / 2.0;
            if let Some(id) = Self::glyph_id_for_char(glyph_cache, '+', font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
                && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
            {
                glyphs.push(glyphon::CustomGlyph {
                    id,
                    left: pen_x + entry.left as f32,
                    top: pen_y_baseline - entry.top as f32,
                    width: entry.width as f32,
                    height: entry.height as f32,
                    color: Some(glyphon::Color::rgb(default_fg.r, default_fg.g, default_fg.b)),
                    snap_to_physical_pixel: true,
                    metadata: 0,
                });
            }
        }

        let text_padding = cell_width * 0.5;
        let close_button_width = tab_bar.close_button_width.max(0.0);
        let mut tab_x = tab_bar.x + button_width;

        for (i, label) in tab_bar.labels.iter().enumerate() {
            let tab_width = tab_bar.widths.get(i).copied().unwrap_or(0.0);

            if tab_bar.active == i {
                let (tab_offset, tab_size) = Self::pixel_rect_to_ndc(
                    tab_x,
                    tab_bar.y,
                    tab_width,
                    tab_bar.height,
                    surface_width,
                    surface_height,
                );
                bg.push(QuadInstance {
                    ndc_offset: tab_offset,
                    ndc_size: tab_size,
                    color: Self::rgb_to_color(active_tab_background, 1.0, premultiplied_alpha),
                });
            }

            let text_top = tab_bar.y + (tab_bar.height - cell_height).max(0.0) / 2.0;
            let pen_y_baseline = text_top + baseline;
            let tab_rect = (tab_x, tab_bar.y, tab_width, tab_bar.height);

            let btn_width = close_button_width.min(tab_width);
            let label_area_width = (tab_width - btn_width).max(0.0);
            let label_pixel_width = label.chars().count() as f32 * cell_width;
            let centered_start = tab_x + ((label_area_width - label_pixel_width) / 2.0).max(text_padding);
            let mut pen_x = centered_start;

            for c in label.chars() {
                if let Some(id) = Self::glyph_id_for_char(glyph_cache, c, font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
                    && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
                {
                    let glyph = glyphon::CustomGlyph {
                        id,
                        left: pen_x + entry.left as f32,
                        top: pen_y_baseline - entry.top as f32,
                        width: entry.width as f32,
                        height: entry.height as f32,
                        color: Some(glyphon::Color::rgb(default_fg.r, default_fg.g, default_fg.b)),
                        snap_to_physical_pixel: true,
                        metadata: 0,
                    };
                    if Self::rect_fully_within(Self::glyph_pixel_rect(&glyph), tab_rect) {
                        glyphs.push(glyph);
                    }
                }
                pen_x += cell_width;
            }

            if btn_width > 0.0 {
                let btn_x = tab_x + tab_width - btn_width;
                let pen_x = btn_x + (btn_width - cell_width).max(0.0) / 2.0;
                if let Some(id) =
                    Self::glyph_id_for_char(glyph_cache, '×', font_system, swash_cache, metrics, attrs, f32::MAX, f32::MAX)
                    && let Some(entry) = glyph_cache.entries.get(id as usize).and_then(|e| e.as_ref())
                {
                    let glyph = glyphon::CustomGlyph {
                        id,
                        left: pen_x + entry.left as f32,
                        top: pen_y_baseline - entry.top as f32,
                        width: entry.width as f32,
                        height: entry.height as f32,
                        color: Some(glyphon::Color::rgb(default_fg.r, default_fg.g, default_fg.b)),
                        snap_to_physical_pixel: true,
                        metadata: 0,
                    };
                    if Self::rect_fully_within(Self::glyph_pixel_rect(&glyph), tab_rect) {
                        glyphs.push(glyph);
                    }
                }
            }

            tab_x += tab_width;
        }

        (bg, glyphs)
    }

    fn menu_pixel_rect(menu: &ContextMenuView<'_>) -> Option<(f32, f32, f32, f32)> {
        if menu.items.is_empty() || menu.item_height <= 0.0 || menu.width <= 0.0 {
            return None;
        }
        let total_height = menu.item_height * menu.items.len() as f32;
        Some((menu.x, menu.y, menu.width, total_height))
    }

    fn rects_intersect(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        let (ax, ay, aw, ah) = a;
        let (bx, by, bw, bh) = b;
        ax < bx + bw && ax + aw > bx && ay < by + bh && ay + ah > by
    }

    fn glyph_pixel_rect(glyph: &glyphon::CustomGlyph) -> (f32, f32, f32, f32) {
        (glyph.left, glyph.top, glyph.width, glyph.height)
    }

    fn rect_fully_within(inner: (f32, f32, f32, f32), outer: (f32, f32, f32, f32)) -> bool {
        let (ix, iy, iw, ih) = inner;
        let (ox, oy, ow, oh) = outer;
        ix >= ox && iy >= oy && ix + iw <= ox + ow && iy + ih <= oy + oh
    }

    fn collect_frame_glyphs<'a>(
        row_renders: impl Iterator<Item = &'a RowRender>,
        overlay_rects: &[(f32, f32, f32, f32)],
    ) -> Vec<glyphon::CustomGlyph> {
        let mut custom_glyphs = Vec::new();
        for row_render in row_renders {
            if overlay_rects.is_empty() {
                custom_glyphs.extend_from_slice(&row_render.glyphs);
            } else {
                custom_glyphs.extend(
                    row_render.glyphs.iter().cloned().filter(|glyph| {
                        !overlay_rects
                            .iter()
                            .any(|rect| Self::rects_intersect(Self::glyph_pixel_rect(glyph), *rect))
                    }),
                );
            }
        }
        custom_glyphs
    }

    #[allow(clippy::too_many_arguments)]
    fn render_panel_into_cache(
        panel: &PanelView<'_>,
        cache: &mut PanelCache,
        surface_resized: bool,
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        default_bg: monkeycode_vt::Rgb,
        background_opacity: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
    ) {
        let rows_usize = panel.rows as usize;
        let cols_usize = panel.cols as usize;
        let cursor = panel
            .cursor
            .filter(|&(r, c, _)| (r as usize) < rows_usize && (c as usize) < cols_usize);
        let rect = (panel.x, panel.y, panel.width, panel.height);

        let panel_resized = surface_resized
            || cache.grid_size != (panel.rows, panel.cols)
            || cache.rect != rect
            || cache.pane_id != Some(panel.pane_id);
        if panel_resized {
            cache.rows = vec![RowRender::default(); rows_usize];
            cache.grid_size = (panel.rows, panel.cols);
            cache.rect = rect;
            cache.prev_cursor = None;
            cache.pane_id = Some(panel.pane_id);
        }

        let mut dirty_rows = vec![panel_resized; rows_usize];
        match &panel.damage {
            monkeycode_vt::Damage::Full => {
                for dirty in dirty_rows.iter_mut() {
                    *dirty = true;
                }
            }
            monkeycode_vt::Damage::Partial(ranges) => {
                for (row, _, _) in ranges {
                    if let Some(dirty) = dirty_rows.get_mut(*row as usize) {
                        *dirty = true;
                    }
                }
            }
        }

        if cursor != cache.prev_cursor {
            if let Some((row, _, _)) = cache.prev_cursor
                && let Some(dirty) = dirty_rows.get_mut(row as usize)
            {
                *dirty = true;
            }
            if let Some((row, _, _)) = cursor
                && let Some(dirty) = dirty_rows.get_mut(row as usize)
            {
                *dirty = true;
            }
        }
        cache.prev_cursor = cursor;

        let cursor_pos = cursor.map(|(row, col, _)| (row, col));
        let cursor_shape = cursor
            .map(|(_, _, shape)| shape)
            .unwrap_or(monkeycode_vt::CursorShape::Block);

        Self::build_dirty_rows(
            &mut cache.rows,
            &dirty_rows,
            glyph_cache,
            font_system,
            swash_cache,
            metrics,
            attrs,
            panel.cells,
            cols_usize,
            cell_width,
            cell_height,
            baseline,
            default_bg,
            background_opacity,
            premultiplied_alpha,
            surface_width,
            surface_height,
            cursor_pos,
            cursor_shape,
            panel.x + CONTENT_PADDING_PX,
            panel.y + CONTENT_PADDING_PX,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        panels: &[PanelView<'_>],
        tab_bar: Option<TabBarView<'_>>,
        context_menu: Option<ContextMenuView<'_>>,
        egui_output: Option<egui::FullOutput>,
    ) -> bool {
        let current_surface_size = (self.surface_config.width, self.surface_config.height);
        let surface_resized = self.surface_size != current_surface_size;
        self.surface_size = current_surface_size;

        if self.panel_caches.len() != panels.len() {
            self.panel_caches = vec![PanelCache::default(); panels.len()];
        }

        let attrs = glyphon::Attrs::new().family(Self::resolve_family(self.font_family.as_str()));
        self.glyph_cache.evicted_this_pass = false;

        for (panel, cache) in panels.iter().zip(self.panel_caches.iter_mut()) {
            Self::render_panel_into_cache(
                panel,
                cache,
                surface_resized,
                &mut self.glyph_cache,
                &mut self.font_system,
                &mut self.swash_cache,
                self.metrics,
                &attrs,
                self.cell_width,
                self.cell_height,
                self.baseline,
                self.default_bg,
                self.background_opacity,
                self.premultiplied_alpha,
                self.surface_config.width as f32,
                self.surface_config.height as f32,
            );
        }

        if self.glyph_cache.evicted_this_pass {
            self.glyph_cache.evicted_this_pass = false;
            for (panel, cache) in panels.iter().zip(self.panel_caches.iter_mut()) {
                let rows_usize = panel.rows as usize;
                let cols_usize = panel.cols as usize;
                let all_dirty = vec![true; rows_usize];
                Self::build_dirty_rows(
                    &mut cache.rows,
                    &all_dirty,
                    &mut self.glyph_cache,
                    &mut self.font_system,
                    &mut self.swash_cache,
                    self.metrics,
                    &attrs,
                    panel.cells,
                    cols_usize,
                    self.cell_width,
                    self.cell_height,
                    self.baseline,
                    self.default_bg,
                    self.background_opacity,
                    self.premultiplied_alpha,
                    self.surface_config.width as f32,
                    self.surface_config.height as f32,
                    cache.prev_cursor.map(|(row, col, _)| (row, col)),
                    cache
                        .prev_cursor
                        .map(|(_, _, shape)| shape)
                        .unwrap_or(monkeycode_vt::CursorShape::Block),
                    panel.x,
                    panel.y,
                );
            }
        }

        let panel_rects: Vec<(f32, f32, f32, f32)> =
            panels.iter().map(|panel| (panel.x, panel.y, panel.width, panel.height)).collect();
        let dividers =
            compute_dividers(&panel_rects, self.surface_config.width as f32, self.surface_config.height as f32);

        let mut overlay_rects: Vec<(f32, f32, f32, f32)> = Vec::new();
        if let Some(rect) = context_menu.as_ref().and_then(Self::menu_pixel_rect) {
            overlay_rects.push(rect);
        }

        let mut bg_instances: Vec<QuadInstance> = Vec::new();
        for cache in &self.panel_caches {
            for row_render in &cache.rows {
                bg_instances.extend_from_slice(&row_render.bg);
            }
        }
        for divider in &dividers {
            let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                divider.0,
                divider.1,
                divider.2,
                divider.3,
                self.surface_config.width as f32,
                self.surface_config.height as f32,
            );
            bg_instances.push(QuadInstance {
                ndc_offset,
                ndc_size,
                color: Self::rgb_to_color(self.divider_color, 1.0, self.premultiplied_alpha),
            });
        }
        let panel_focus_rects: Vec<(f32, f32, f32, f32, bool)> =
            panels.iter().map(|panel| (panel.x, panel.y, panel.width, panel.height, panel.focused)).collect();
        for rect in compute_focus_border_rects(&panel_focus_rects, FOCUS_BORDER_THICKNESS_PX) {
            let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                self.surface_config.width as f32,
                self.surface_config.height as f32,
            );
            bg_instances.push(QuadInstance {
                ndc_offset,
                ndc_size,
                color: Self::rgb_to_color(self.focus_border_color, 1.0, self.premultiplied_alpha),
            });
        }
        for panel in panels.iter().filter(|panel| panel.bell_flash) {
            let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                panel.x,
                panel.y,
                panel.width,
                panel.height,
                self.surface_config.width as f32,
                self.surface_config.height as f32,
            );
            bg_instances.push(QuadInstance {
                ndc_offset,
                ndc_size,
                color: Self::rgb_to_color(BELL_FLASH_COLOR, BELL_FLASH_ALPHA, self.premultiplied_alpha),
            });
        }
        for panel in panels.iter().filter(|panel| panel.external_input_flash) {
            for rect in
                compute_focus_border_quads(panel.x, panel.y, panel.width, panel.height, FOCUS_BORDER_THICKNESS_PX)
            {
                let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    self.surface_config.width as f32,
                    self.surface_config.height as f32,
                );
                bg_instances.push(QuadInstance {
                    ndc_offset,
                    ndc_size,
                    color: Self::rgb_to_color(EXTERNAL_INPUT_FLASH_COLOR, 1.0, self.premultiplied_alpha),
                });
            }
        }
        for panel in panels.iter() {
            let Some(agent_status) = panel.agent_status else {
                continue;
            };
            let (ndc_offset, ndc_size) = Self::pixel_rect_to_ndc(
                panel.x + panel.width - AGENT_STATUS_INDICATOR_MARGIN_PX - AGENT_STATUS_INDICATOR_SIZE_PX,
                panel.y + AGENT_STATUS_INDICATOR_MARGIN_PX,
                AGENT_STATUS_INDICATOR_SIZE_PX,
                AGENT_STATUS_INDICATOR_SIZE_PX,
                self.surface_config.width as f32,
                self.surface_config.height as f32,
            );
            bg_instances.push(QuadInstance {
                ndc_offset,
                ndc_size,
                color: Self::rgb_to_color(agent_status_color(agent_status), 1.0, self.premultiplied_alpha),
            });
        }
        let mut custom_glyphs = Self::collect_frame_glyphs(
            self.panel_caches.iter().flat_map(|cache| cache.rows.iter()),
            &overlay_rects,
        );

        if let Some(tab_bar) = tab_bar.as_ref() {
            let (tab_bar_bg, tab_bar_glyphs) = Self::build_tab_bar_render(
                &mut self.glyph_cache,
                &mut self.font_system,
                &mut self.swash_cache,
                self.metrics,
                &attrs,
                self.cell_width,
                self.cell_height,
                self.baseline,
                self.premultiplied_alpha,
                self.surface_config.width as f32,
                self.surface_config.height as f32,
                self.default_bg,
                self.default_fg,
                self.focus_border_color,
                tab_bar,
            );
            bg_instances.extend(tab_bar_bg);
            custom_glyphs.extend(tab_bar_glyphs);
        }

        if let Some(menu) = context_menu.as_ref() {
            let (menu_bg, menu_glyphs) = Self::build_context_menu_render(
                &mut self.glyph_cache,
                &mut self.font_system,
                &mut self.swash_cache,
                self.metrics,
                &attrs,
                self.cell_width,
                self.cell_height,
                self.baseline,
                self.premultiplied_alpha,
                self.surface_config.width as f32,
                self.surface_config.height as f32,
                self.default_bg,
                self.default_fg,
                self.focus_border_color,
                menu,
            );
            bg_instances.extend(menu_bg);
            custom_glyphs.extend(menu_glyphs);
        }

        self.write_quad_instances(&bg_instances);

        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(texture)
            | wgpu::CurrentSurfaceTexture::Suboptimal(texture) => texture,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.reconfigure();
                return true;
            }
            wgpu::CurrentSurfaceTexture::Timeout => return true,
            wgpu::CurrentSurfaceTexture::Occluded | wgpu::CurrentSurfaceTexture::Validation => {
                return false;
            }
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
            buffer: &self.empty_buffer,
            left: 0.0,
            top: 0.0,
            scale: 1.0,
            bounds: glyphon::TextBounds::default(),
            default_color: self.font_color,
            custom_glyphs: &custom_glyphs,
        };

        let entries = &self.glyph_cache.entries;
        self.text_renderer
            .prepare_with_custom(
                &self.device,
                &self.queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                [text_area],
                &mut self.swash_cache,
                |request: glyphon::RasterizeCustomGlyphRequest| {
                    entries
                        .get(request.id as usize)
                        .and_then(|entry| entry.as_ref())
                        .map(|cached| glyphon::RasterizedCustomGlyph {
                            data: cached.data.clone(),
                            content_type: cached.content_type,
                        })
                },
            )
            .expect("failed to prepare glyphon text");

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("monkeycode_renderer frame encoder"),
            });

        let egui_paint = if let Some(full_output) = egui_output {
            for (id, deltas) in &full_output.textures_delta.set {
                for delta in deltas {
                    self.egui_renderer.update_texture(&self.device, &self.queue, *id, delta);
                }
            }
            let paint_jobs = self.egui_ctx.tessellate(full_output.shapes, full_output.pixels_per_point);
            let screen_descriptor = egui_wgpu::ScreenDescriptor {
                size_in_pixels: [self.surface_config.width, self.surface_config.height],
                pixels_per_point: full_output.pixels_per_point,
            };
            self.egui_renderer.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &paint_jobs,
                &screen_descriptor,
            );
            Some((paint_jobs, screen_descriptor, full_output.textures_delta.free.clone()))
        } else {
            None
        };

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

            if !bg_instances.is_empty() {
                pass.set_pipeline(&self.quad_pipeline);
                pass.set_vertex_buffer(0, self.quad_vertex_buffer.slice(..));
                pass.set_vertex_buffer(1, self.quad_instance_buffer.slice(..));
                pass.draw(0..4, 0..bg_instances.len() as u32);
            }

            self.text_renderer
                .render(&self.atlas, &self.viewport, &mut pass)
                .expect("failed to render glyphon text");

            if let Some((paint_jobs, screen_descriptor, _)) = egui_paint.as_ref() {
                let mut egui_pass = pass.forget_lifetime();
                self.egui_renderer.render(&mut egui_pass, paint_jobs, screen_descriptor);
            }
        }

        if let Some((_, _, free)) = egui_paint.as_ref() {
            for id in free {
                self.egui_renderer.free_texture(id);
            }
        }

        self.queue.submit(Some(encoder.finish()));
        self.queue.present(surface_texture);
        self.atlas.trim();
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn build_dirty_rows(
        row_cache: &mut [RowRender],
        dirty_rows: &[bool],
        glyph_cache: &mut GlyphCache,
        font_system: &mut glyphon::FontSystem,
        swash_cache: &mut glyphon::SwashCache,
        metrics: glyphon::Metrics,
        attrs: &glyphon::Attrs,
        cells: &[monkeycode_vt::Cell],
        cols: usize,
        cell_width: f32,
        cell_height: f32,
        baseline: f32,
        default_bg: monkeycode_vt::Rgb,
        background_opacity: f32,
        premultiplied_alpha: bool,
        surface_width: f32,
        surface_height: f32,
        cursor: Option<(u16, u16)>,
        cursor_shape: monkeycode_vt::CursorShape,
        origin_x: f32,
        origin_y: f32,
    ) {
        for (row, dirty) in dirty_rows.iter().enumerate() {
            if !dirty {
                continue;
            }
            let cursor_col = cursor
                .and_then(|(r, c)| (r as usize == row).then_some((c as usize, cursor_shape)));
            row_cache[row] = Self::build_row(
                glyph_cache,
                font_system,
                swash_cache,
                metrics,
                attrs,
                cells,
                row,
                cols,
                cell_width,
                cell_height,
                baseline,
                default_bg,
                background_opacity,
                premultiplied_alpha,
                surface_width,
                surface_height,
                cursor_col,
                origin_x,
                origin_y,
            );
        }
    }

    fn write_quad_instances(&mut self, instances: &[QuadInstance]) {
        if instances.is_empty() {
            return;
        }
        let bytes: &[u8] = unsafe {
            std::slice::from_raw_parts(
                instances.as_ptr() as *const u8,
                std::mem::size_of_val(instances),
            )
        };
        if bytes.len() as u64 > self.quad_instance_capacity {
            let new_capacity = (bytes.len() as u64).next_power_of_two();
            self.quad_instance_buffer.destroy();
            self.quad_instance_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("monkeycode_renderer bg instances"),
                size: new_capacity,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.quad_instance_capacity = new_capacity;
        }
        self.queue
            .write_buffer(&self.quad_instance_buffer, 0, bytes);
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

    fn measure_baseline(
        font_family: &str,
        font_system: &mut glyphon::FontSystem,
        metrics: glyphon::Metrics,
    ) -> f32 {
        let mut buffer = glyphon::Buffer::new(font_system, metrics);
        let attrs = glyphon::Attrs::new().family(Self::resolve_family(font_family));
        buffer.set_text("M", &attrs, glyphon::Shaping::Basic, None);
        buffer.shape_until_scroll(font_system, false);
        buffer
            .layout_runs()
            .next()
            .map(|run| run.line_y)
            .unwrap_or(metrics.line_height * 0.8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_cache_reuses_the_same_id_for_a_repeated_char() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let first = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            'A',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );
        let second = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            'A',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        assert!(first.is_some());
        assert_eq!(first, second);
        assert_eq!(glyph_cache.entries.len(), 1);
    }

    #[test]
    fn glyph_cache_assigns_distinct_ids_to_distinct_chars() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let a = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            'A',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );
        let b = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            'B',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        assert!(a.is_some());
        assert!(b.is_some());
        assert_ne!(a, b);
    }

    #[test]
    fn glyph_cache_returns_none_for_a_space_without_repeating_shaping_work() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let first = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            ' ',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );
        let second = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            ' ',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        assert_eq!(first, None);
        assert_eq!(second, None);
        assert_eq!(glyph_cache.entries.len(), 1);
    }

    #[test]
    fn pixel_rect_to_ndc_maps_top_left_cell_to_top_left_ndc_corner() {
        let (offset, size) = Renderer::pixel_rect_to_ndc(0.0, 0.0, 10.0, 20.0, 100.0, 200.0);
        assert_eq!(offset, [-1.0, 1.0]);
        assert!((size[0] - 0.2).abs() < 1e-6);
        assert!((size[1] - (-0.2)).abs() < 1e-6);
    }

    #[test]
    fn rgb_to_color_premultiplies_only_when_requested() {
        let rgb = monkeycode_vt::Rgb { r: 255, g: 0, b: 0 };
        let straight = Renderer::rgb_to_color(rgb, 0.5, false);
        assert_eq!(straight, [1.0, 0.0, 0.0, 0.5]);
        let premultiplied = Renderer::rgb_to_color(rgb, 0.5, true);
        assert_eq!(premultiplied, [0.5, 0.0, 0.0, 0.5]);
    }

    #[test]
    fn box_drawing_quads_draws_a_full_width_bar_for_a_horizontal_line() {
        let quads = Renderer::box_drawing_quads('\u{2500}', 10.0, 20.0)
            .expect("U+2500 should be handled procedurally");
        assert_eq!(quads.len(), 1);
        let (x, _y, w, h) = quads[0];
        assert_eq!(x, 0.0);
        assert_eq!(w, 10.0);
        assert!(h > 0.0 && h < 20.0);
    }

    #[test]
    fn build_row_renders_adjacent_horizontal_lines_as_one_continuous_bar_in_absolute_pixels() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells = vec![
            monkeycode_vt::Cell { c: '\u{2500}', bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell { c: '\u{2500}', bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell { c: '\u{2500}', bg: default_bg, ..monkeycode_vt::Cell::default() },
        ];
        let (cell_width, cell_height) = (7.8, 16.25);
        let (surface_width, surface_height) = (800.0, 400.0);

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            3,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 3);
        for pair in row.bg.windows(2) {
            let left_right_edge_ndc = pair[0].ndc_offset[0] + pair[0].ndc_size[0];
            let right_left_edge_ndc = pair[1].ndc_offset[0];
            assert!(
                (left_right_edge_ndc - right_left_edge_ndc).abs() < 1e-5,
                "gap or overlap between adjacent box-drawing segments: {left_right_edge_ndc} vs {right_left_edge_ndc}"
            );
        }
    }

    #[test]
    fn box_drawing_quads_full_block_covers_the_entire_cell() {
        let quads =
            Renderer::box_drawing_quads('\u{2588}', 8.0, 18.0).expect("U+2588 should draw a quad");
        assert_eq!(quads, vec![(0.0, 0.0, 8.0, 18.0)]);
    }

    #[test]
    fn box_drawing_quads_lower_eighth_blocks_scale_from_the_bottom() {
        let (w, h) = (8.0, 16.0);
        let one_eighth = Renderer::box_drawing_quads('\u{2581}', w, h).unwrap();
        assert_eq!(one_eighth, vec![(0.0, h - h / 8.0, w, h / 8.0)]);

        let seven_eighths = Renderer::box_drawing_quads('\u{2587}', w, h).unwrap();
        assert_eq!(seven_eighths, vec![(0.0, h / 8.0, w, h * 7.0 / 8.0)]);
    }

    #[test]
    fn box_drawing_quads_left_eighth_blocks_scale_from_the_left() {
        let (w, h) = (8.0, 16.0);
        let seven_eighths = Renderer::box_drawing_quads('\u{2589}', w, h).unwrap();
        assert_eq!(seven_eighths, vec![(0.0, 0.0, w * 7.0 / 8.0, h)]);

        let one_eighth = Renderer::box_drawing_quads('\u{258F}', w, h).unwrap();
        assert_eq!(one_eighth, vec![(0.0, 0.0, w / 8.0, h)]);
    }

    #[test]
    fn box_drawing_quads_right_half_block_is_right_aligned_not_left() {
        let quads = Renderer::box_drawing_quads('\u{2590}', 8.0, 16.0).unwrap();
        assert_eq!(quads, vec![(4.0, 0.0, 4.0, 16.0)]);
    }

    #[test]
    fn box_drawing_quads_upper_and_right_one_eighth_blocks() {
        let (w, h) = (8.0, 16.0);
        assert_eq!(
            Renderer::box_drawing_quads('\u{2594}', w, h).unwrap(),
            vec![(0.0, 0.0, w, h / 8.0)]
        );
        assert_eq!(
            Renderer::box_drawing_quads('\u{2595}', w, h).unwrap(),
            vec![(w * 7.0 / 8.0, 0.0, w / 8.0, h)]
        );
    }

    #[test]
    fn box_drawing_quads_shade_blocks_fill_the_whole_cell_with_increasing_alpha() {
        let (w, h) = (8.0, 16.0);
        let light = Renderer::box_drawing_quads('\u{2591}', w, h).unwrap();
        let medium = Renderer::box_drawing_quads('\u{2592}', w, h).unwrap();
        let dark = Renderer::box_drawing_quads('\u{2593}', w, h).unwrap();
        assert_eq!(light, vec![(0.0, 0.0, w, h)]);
        assert_eq!(medium, vec![(0.0, 0.0, w, h)]);
        assert_eq!(dark, vec![(0.0, 0.0, w, h)]);

        assert_eq!(Renderer::box_drawing_alpha('\u{2591}'), 0.25);
        assert_eq!(Renderer::box_drawing_alpha('\u{2592}'), 0.5);
        assert_eq!(Renderer::box_drawing_alpha('\u{2593}'), 0.75);
        assert_eq!(Renderer::box_drawing_alpha('\u{2588}'), 1.0);
    }

    #[test]
    fn box_drawing_quads_upper_left_upper_right_lower_left_matches_claude_logo_glyph() {
        let quads = Renderer::box_drawing_quads('\u{259B}', 10.0, 20.0)
            .expect("U+259B (used by the Claude Code splash logo) should draw procedurally");
        assert_eq!(quads.len(), 3);
    }

    #[test]
    fn box_drawing_quads_returns_none_for_an_ordinary_letter() {
        assert!(Renderer::box_drawing_quads('A', 10.0, 20.0).is_none());
    }

    #[test]
    fn box_drawing_quads_double_horizontal_and_vertical_draw_two_parallel_lines_each() {
        let h = Renderer::box_drawing_quads('\u{2550}', 10.0, 20.0).unwrap();
        assert_eq!(h.len(), 2);
        assert!(h[0].1 < h[1].1, "the two horizontal lines should be at different heights");
        for &(_, _, w, _) in &h {
            assert_eq!(w, 10.0, "a full double horizontal line spans the whole cell width");
        }

        let v = Renderer::box_drawing_quads('\u{2551}', 10.0, 20.0).unwrap();
        assert_eq!(v.len(), 2);
        assert!(v[0].0 < v[1].0, "the two vertical lines should be at different x positions");
        for &(_, _, _, h) in &v {
            assert_eq!(h, 20.0, "a full double vertical line spans the whole cell height");
        }
    }

    #[test]
    fn box_drawing_quads_pure_double_corner_draws_four_quads() {
        let quads = Renderer::box_drawing_quads('\u{2554}', 10.0, 20.0)
            .expect("U+2554 DOUBLE DOWN AND RIGHT should draw procedurally");
        assert_eq!(quads.len(), 4);
    }

    #[test]
    fn box_drawing_quads_mixed_single_and_double_corner_draws_three_quads() {
        let quads = Renderer::box_drawing_quads('\u{2552}', 10.0, 20.0)
            .expect("U+2552 DOWN SINGLE AND RIGHT DOUBLE should draw procedurally");
        assert_eq!(quads.len(), 3);
    }

    #[test]
    fn box_drawing_quads_every_double_line_box_drawing_char_is_handled() {
        for c in '\u{2550}'..='\u{256C}' {
            assert!(
                Renderer::box_drawing_quads(c, 10.0, 20.0).is_some(),
                "U+{:04X} ({c:?}) should be drawn procedurally",
                c as u32
            );
        }
    }

    #[test]
    fn build_row_renders_adjacent_double_horizontal_lines_as_continuous_bars() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells = vec![
            monkeycode_vt::Cell { c: '\u{2550}', bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell { c: '\u{2550}', bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell { c: '\u{2550}', bg: default_bg, ..monkeycode_vt::Cell::default() },
        ];
        let (cell_width, cell_height) = (7.8, 16.25);

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            3,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 6, "3 cells x 2 parallel lines each");
        let mut top_lines: Vec<_> = row.bg.iter().filter(|q| q.ndc_offset[1] == row.bg[0].ndc_offset[1]).collect();
        top_lines.sort_by(|a, b| a.ndc_offset[0].partial_cmp(&b.ndc_offset[0]).unwrap());
        for pair in top_lines.windows(2) {
            let left_right_edge = pair[0].ndc_offset[0] + pair[0].ndc_size[0];
            let right_left_edge = pair[1].ndc_offset[0];
            assert!(
                (left_right_edge - right_left_edge).abs() < 1e-5,
                "gap or overlap between adjacent double-line segments"
            );
        }
    }

    #[test]
    fn build_row_draws_box_drawing_chars_as_quads_not_glyphs() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells = vec![
            monkeycode_vt::Cell { c: '\u{2500}', bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell { c: '\u{2500}', bg: default_bg, ..monkeycode_vt::Cell::default() },
        ];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            2,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert!(row.glyphs.is_empty());
        assert_eq!(row.bg.len(), 2);
    }

    #[test]
    fn build_row_never_looks_up_a_glyph_for_a_space_regardless_of_style() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells = vec![
            monkeycode_vt::Cell { c: ' ', bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell { c: ' ', bold: true, bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell { c: ' ', italic: true, bg: default_bg, ..monkeycode_vt::Cell::default() },
            monkeycode_vt::Cell {
                c: ' ',
                bold: true,
                italic: true,
                bg: default_bg,
                ..monkeycode_vt::Cell::default()
            },
        ];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            4,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert!(row.glyphs.is_empty());
        assert!(
            glyph_cache.entries.is_empty(),
            "a space in any bold/italic combination must never trigger font lookup or the \
             expensive font-wide fallback scan, since no font ever has visible ink for it"
        );
    }

    #[test]
    fn build_row_skips_background_matching_default_and_glyph_for_wide_spacer() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let plain = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            ..monkeycode_vt::Cell::default()
        };
        let spacer = monkeycode_vt::Cell {
            wide_spacer: true,
            bg: default_bg,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![plain, spacer];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            2,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert!(row.bg.is_empty());
        assert_eq!(row.glyphs.len(), 1);
    }

    #[test]
    fn build_row_bakes_real_surface_dimensions_into_background_ndc() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let highlighted = monkeycode_vt::Cell {
            c: 'A',
            bg: monkeycode_vt::Rgb {
                r: 10,
                g: 20,
                b: 30,
            },
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![highlighted];
        let (cell_width, cell_height) = (10.0, 20.0);
        let (surface_width, surface_height) = (800.0, 400.0);

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            0.0,
            0.0,
        );

        let expected = Renderer::pixel_rect_to_ndc(
            0.0,
            0.0,
            cell_width,
            cell_height,
            surface_width,
            surface_height,
        );
        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].ndc_offset, expected.0);
        assert_eq!(row.bg[0].ndc_size, expected.1);
        assert!(row.bg[0].ndc_size[0].abs() < 1.0);
        assert!(row.bg[0].ndc_size[1].abs() < 1.0);
    }

    #[test]
    fn build_row_swaps_fg_and_bg_for_inverse_cells() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let bg = monkeycode_vt::Rgb { r: 5, g: 5, b: 5 };
        let inverse_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg,
            inverse: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![inverse_cell];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
        assert_eq!(
            row.glyphs[0].color,
            Some(glyphon::Color::rgb(bg.r, bg.g, bg.b))
        );
    }

    #[test]
    fn build_row_swaps_fg_and_bg_for_the_cursor_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let bg = default_bg;
        let plain_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![plain_cell];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            Some((0, monkeycode_vt::CursorShape::Block)),
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
        assert_eq!(
            row.glyphs[0].color,
            Some(glyphon::Color::rgb(bg.r, bg.g, bg.b))
        );
    }

    #[test]
    fn build_row_draws_a_narrow_beam_quad_for_a_beam_cursor_without_swapping_fg_and_bg() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let plain_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![plain_cell];
        let (cell_width, cell_height) = (10.0, 20.0);
        let (surface_width, surface_height) = (800.0, 400.0);

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            Some((0, monkeycode_vt::CursorShape::Beam)),
            0.0,
            0.0,
        );

        let beam_width = (cell_width / 8.0).max(1.0).min(cell_width);
        let expected = Renderer::pixel_rect_to_ndc(
            0.0,
            0.0,
            beam_width,
            cell_height,
            surface_width,
            surface_height,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].ndc_offset, expected.0);
        assert_eq!(row.bg[0].ndc_size, expected.1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
        assert_eq!(
            row.glyphs[0].color,
            Some(glyphon::Color::rgb(fg.r, fg.g, fg.b))
        );
    }

    #[test]
    fn build_row_draws_a_thin_quad_at_the_bottom_for_an_underline_cursor_without_swapping_fg_and_bg()
     {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let plain_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![plain_cell];
        let (cell_width, cell_height) = (10.0, 20.0);
        let (surface_width, surface_height) = (800.0, 400.0);

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            Some((0, monkeycode_vt::CursorShape::Underline)),
            0.0,
            0.0,
        );

        let cursor_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
        let expected = Renderer::pixel_rect_to_ndc(
            0.0,
            cell_height - cursor_thickness,
            cell_width,
            cursor_thickness,
            surface_width,
            surface_height,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].ndc_offset, expected.0);
        assert_eq!(row.bg[0].ndc_size, expected.1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
        assert_eq!(
            row.glyphs[0].color,
            Some(glyphon::Color::rgb(fg.r, fg.g, fg.b))
        );
    }

    #[test]
    fn build_row_double_inverts_back_to_normal_when_cursor_sits_on_an_inverse_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let bg = monkeycode_vt::Rgb { r: 5, g: 5, b: 5 };
        let inverse_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg,
            inverse: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![inverse_cell];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            Some((0, monkeycode_vt::CursorShape::Block)),
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(bg, 1.0, false));
        assert_eq!(
            row.glyphs[0].color,
            Some(glyphon::Color::rgb(fg.r, fg.g, fg.b))
        );
    }

    #[test]
    fn glyph_cache_evicts_oldest_entry_and_never_exceeds_its_capacity() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let distinct_chars = (0x3400u32..)
            .filter_map(char::from_u32)
            .take(GLYPH_CACHE_CAPACITY * 2);

        for c in distinct_chars {
            let _ = Renderer::glyph_id_for_char(
                &mut glyph_cache,
                c,
                &mut font_system,
                &mut swash_cache,
                metrics,
                &attrs,
                        f32::MAX,
            f32::MAX,
        );
            assert!(glyph_cache.entries.len() <= GLYPH_CACHE_CAPACITY);
        }

        assert_eq!(glyph_cache.entries.len(), GLYPH_CACHE_CAPACITY);
        assert!(glyph_cache.evicted_this_pass);
    }

    #[test]
    fn glyph_id_for_char_never_returns_an_id_without_a_corresponding_cached_entry() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let distinct_chars = (0x3400u32..)
            .filter_map(char::from_u32)
            .take(GLYPH_CACHE_CAPACITY * 3);

        for c in distinct_chars {
            if let Some(id) = Renderer::glyph_id_for_char(
                &mut glyph_cache,
                c,
                &mut font_system,
                &mut swash_cache,
                metrics,
                &attrs,
                        f32::MAX,
            f32::MAX,
        ) {
                assert!(glyph_cache.entries[id as usize].is_some());
            }
        }
    }

    #[test]
    fn build_row_inverts_fg_and_bg_for_a_selected_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cell_fg = monkeycode_vt::Rgb {
            r: 0xff,
            g: 0xff,
            b: 0xff,
        };
        let selected_cell = monkeycode_vt::Cell {
            c: 'A',
            fg: cell_fg,
            bg: default_bg,
            selected: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![selected_cell];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(cell_fg, 1.0, false));
    }

    #[test]
    fn build_row_lets_the_cursor_take_priority_over_a_selected_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let selected_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            selected: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![selected_cell];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            Some((0, monkeycode_vt::CursorShape::Block)),
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
    }

    #[test]
    fn build_row_attenuates_the_foreground_color_for_dim_cells() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let dim_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            dim: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![dim_cell];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert!(row.bg.is_empty());
        let dimmed = Renderer::dim_color(fg);
        assert!(dimmed.r < fg.r && dimmed.g < fg.g && dimmed.b < fg.b);
        assert_eq!(
            row.glyphs[0].color,
            Some(glyphon::Color::rgb(dimmed.r, dimmed.g, dimmed.b))
        );
    }

    #[test]
    fn build_row_skips_the_glyph_for_a_hidden_cell_but_still_draws_its_background() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let bg = monkeycode_vt::Rgb {
            r: 10,
            g: 20,
            b: 30,
        };
        let hidden_cell = monkeycode_vt::Cell {
            c: 'A',
            bg,
            hidden: true,
            underline: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![hidden_cell];

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.glyphs.len(), 0);
        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(bg, 1.0, false));
    }

    #[test]
    fn build_row_draws_a_thin_underline_quad_at_the_bottom_of_the_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let underlined_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            underline: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![underlined_cell];
        let (cell_width, cell_height) = (10.0, 20.0);
        let (surface_width, surface_height) = (800.0, 400.0);

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            0.0,
            0.0,
        );

        let underline_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
        let expected = Renderer::pixel_rect_to_ndc(
            0.0,
            cell_height - underline_thickness,
            cell_width,
            underline_thickness,
            surface_width,
            surface_height,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].ndc_offset, expected.0);
        assert_eq!(row.bg[0].ndc_size, expected.1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
    }

    #[test]
    fn build_row_resolves_a_distinct_bold_glyph_when_a_bold_variant_is_installed() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let plain_cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            ..monkeycode_vt::Cell::default()
        };
        let bold_cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            bold: true,
            ..monkeycode_vt::Cell::default()
        };

        let mut normal_cache = GlyphCache::default();
        let normal_row = Renderer::build_row(
            &mut normal_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[plain_cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );
        let mut bold_cache = GlyphCache::default();
        let bold_row = Renderer::build_row(
            &mut bold_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[bold_cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        let normal_entry = normal_cache.entries[normal_row.glyphs[0].id as usize]
            .as_ref()
            .expect("plain glyph must rasterize");
        let bold_entry = bold_cache.entries[bold_row.glyphs[0].id as usize]
            .as_ref()
            .expect("bold glyph must rasterize");

        assert!(
            normal_entry.data != bold_entry.data || normal_entry.width != bold_entry.width,
            "expected a genuine bold font variant to resolve to a visually distinct glyph"
        );
    }

    #[test]
    fn build_row_degrades_sanely_for_a_bold_cell_with_an_unresolvable_family() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(glyphon::Family::Name(
            "a-font-family-that-definitely-does-not-exist-anywhere",
        ));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let bold_cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            bold: true,
            ..monkeycode_vt::Cell::default()
        };

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[bold_cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.glyphs.len(), 1);
        for glyph in &row.glyphs {
            assert!(glyph_cache.entries[glyph.id as usize].is_some());
        }
    }

    #[test]
    fn build_row_composes_inverse_and_dim_without_panicking_or_nonsensical_colors() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let bg = monkeycode_vt::Rgb { r: 5, g: 5, b: 5 };
        let cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg,
            inverse: true,
            dim: true,
            bold: true,
            underline: true,
            ..monkeycode_vt::Cell::default()
        };

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        let dimmed_source_fg = Renderer::dim_color(fg);
        assert_eq!(row.bg.len(), 2);
        assert_eq!(
            row.bg[0].color,
            Renderer::rgb_to_color(dimmed_source_fg, 1.0, false)
        );
        assert_eq!(
            row.glyphs[0].color,
            Some(glyphon::Color::rgb(bg.r, bg.g, bg.b))
        );
        assert_eq!(row.bg[1].color, Renderer::rgb_to_color(bg, 1.0, false));
    }

    #[test]
    fn build_row_composes_selection_and_underline_without_panicking() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            selected: true,
            underline: true,
            ..monkeycode_vt::Cell::default()
        };

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 2);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
        assert_eq!(
            row.bg[1].color,
            Renderer::rgb_to_color(default_bg, 1.0, false)
        );
    }

    #[test]
    fn build_row_draws_a_thin_strikeout_quad_at_mid_height_of_the_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let strikeout_cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            strikeout: true,
            ..monkeycode_vt::Cell::default()
        };

        let cells = vec![strikeout_cell];
        let (cell_width, cell_height) = (10.0, 20.0);
        let (surface_width, surface_height) = (800.0, 400.0);

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            0.0,
            0.0,
        );

        let strikeout_thickness = (cell_height / 14.0).max(1.0).min(cell_height);
        let expected = Renderer::pixel_rect_to_ndc(
            0.0,
            (cell_height - strikeout_thickness) / 2.0,
            cell_width,
            strikeout_thickness,
            surface_width,
            surface_height,
        );

        assert_eq!(row.bg.len(), 1);
        assert_eq!(row.bg[0].ndc_offset, expected.0);
        assert_eq!(row.bg[0].ndc_size, expected.1);
        assert_eq!(row.bg[0].color, Renderer::rgb_to_color(fg, 1.0, false));
    }

    #[test]
    fn build_row_skips_the_strikeout_quad_for_a_hidden_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            strikeout: true,
            hidden: true,
            ..monkeycode_vt::Cell::default()
        };

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert!(row.bg.is_empty());
        assert!(row.glyphs.is_empty());
    }

    #[test]
    fn build_row_resolves_a_distinct_italic_glyph_when_a_real_italic_variant_is_installed() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(glyphon::Family::Name("JetBrainsMono Nerd Font Mono"));
        let mut swash_cache = glyphon::SwashCache::new();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let plain_cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            ..monkeycode_vt::Cell::default()
        };
        let italic_cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            italic: true,
            ..monkeycode_vt::Cell::default()
        };

        let mut normal_cache = GlyphCache::default();
        let normal_row = Renderer::build_row(
            &mut normal_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[plain_cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );
        let mut italic_cache = GlyphCache::default();
        let italic_row = Renderer::build_row(
            &mut italic_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[italic_cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        let normal_entry = normal_cache.entries[normal_row.glyphs[0].id as usize]
            .as_ref()
            .expect("plain glyph must rasterize");
        let italic_entry = italic_cache.entries[italic_row.glyphs[0].id as usize]
            .as_ref()
            .expect("italic glyph must rasterize");

        assert!(
            normal_entry.data != italic_entry.data || normal_entry.width != italic_entry.width,
            "expected a genuine italic font variant to resolve to a visually distinct glyph"
        );
    }

    #[test]
    fn build_row_degrades_sanely_for_an_italic_cell_with_an_unresolvable_family() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(glyphon::Family::Name(
            "a-font-family-that-definitely-does-not-exist-anywhere",
        ));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let italic_cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            italic: true,
            ..monkeycode_vt::Cell::default()
        };

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[italic_cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.glyphs.len(), 1);
        for glyph in &row.glyphs {
            assert!(glyph_cache.entries[glyph.id as usize].is_some());
        }
    }

    #[test]
    fn build_row_composes_bold_and_italic_into_one_combined_glyph_lookup() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(glyphon::Family::Name("JetBrainsMono Nerd Font Mono"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cell = monkeycode_vt::Cell {
            c: 'A',
            bg: default_bg,
            bold: true,
            italic: true,
            ..monkeycode_vt::Cell::default()
        };

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.glyphs.len(), 1);
        let entry = glyph_cache.entries[row.glyphs[0].id as usize]
            .as_ref()
            .expect("bold+italic glyph must rasterize");
        assert!(entry.width > 0);
        assert!(entry.height > 0);
    }

    #[test]
    fn build_row_composes_strikeout_with_selection_and_underline_without_panicking() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let fg = monkeycode_vt::Rgb {
            r: 200,
            g: 200,
            b: 200,
        };
        let cell = monkeycode_vt::Cell {
            c: 'A',
            fg,
            bg: default_bg,
            selected: true,
            underline: true,
            strikeout: true,
            italic: true,
            ..monkeycode_vt::Cell::default()
        };

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &[cell],
            0,
            1,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.bg.len(), 3);
        assert_eq!(row.glyphs.len(), 1);
    }

    #[test]
    fn glyph_id_for_char_caches_italic_and_normal_variants_of_the_same_character_separately() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(glyphon::Family::Name("JetBrainsMono Nerd Font Mono"));
        let italic_attrs = attrs.clone().style(glyphon::Style::Italic);
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let normal_id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            'A',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        )
        .expect("normal glyph must rasterize");
        let italic_id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            'A',
            &mut font_system,
            &mut swash_cache,
            metrics,
            &italic_attrs,
                    f32::MAX,
            f32::MAX,
        )
        .expect("italic glyph must rasterize");

        assert_ne!(normal_id, italic_id);
        assert_eq!(glyph_cache.entries.len(), 2);
    }

    #[test]
    fn should_skip_resize_only_when_requested_size_matches_current() {
        assert!(Renderer::should_skip_resize((800, 600), (800, 600)));
        assert!(!Renderer::should_skip_resize((800, 600), (640, 480)));
    }

    #[test]
    fn build_egui_style_matches_the_configured_terminal_colors() {
        let mut config = monkeycode_config::Config::default();
        config.colors.background = monkeycode_vt::Rgb { r: 10, g: 20, b: 30 };
        config.colors.foreground = monkeycode_vt::Rgb { r: 200, g: 210, b: 220 };
        config.colors.focus_border_color = monkeycode_vt::Rgb { r: 255, g: 0, b: 0 };

        let style = Renderer::build_egui_style(&config);

        assert_eq!(style.visuals.window_fill, egui::Color32::from_rgb(10, 20, 30));
        assert_eq!(style.visuals.panel_fill, egui::Color32::from_rgb(10, 20, 30));
        assert_eq!(style.visuals.override_text_color, Some(egui::Color32::from_rgb(200, 210, 220)));
        assert_eq!(style.visuals.hyperlink_color, egui::Color32::from_rgb(255, 0, 0));
    }

    #[test]
    fn shade_color_clamps_instead_of_wrapping_at_the_edges() {
        let white = egui::Color32::from_rgb(250, 250, 250);
        let black = egui::Color32::from_rgb(5, 5, 5);
        assert_eq!(Renderer::shade_color(white, 50), egui::Color32::from_rgb(255, 255, 255));
        assert_eq!(Renderer::shade_color(black, -50), egui::Color32::from_rgb(0, 0, 0));
    }

    #[test]
    fn physical_font_size_multiplies_logical_size_by_scale_factor() {
        assert_eq!(Renderer::physical_font_size(13.0, 1.0), 13.0);
        assert_eq!(Renderer::physical_font_size(13.0, 1.5), 19.5);
        assert_eq!(Renderer::physical_font_size(13.0, 2.0), 26.0);
        assert_eq!(Renderer::physical_font_size(13.0, 1.25), 16.25);
    }

    #[test]
    fn physical_font_size_clamps_a_broken_compositor_scale_factor_to_one() {
        assert_eq!(Renderer::physical_font_size(13.0, 0.0), 13.0);
        assert_eq!(Renderer::physical_font_size(13.0, -1.0), 13.0);
        assert_eq!(Renderer::physical_font_size(13.0, f64::NAN), 13.0);
        assert_eq!(Renderer::physical_font_size(13.0, f64::INFINITY), 13.0);
    }

    const NERD_FONT_GEAR_ICON: char = '\u{F013}';

    #[test]
    fn rasterize_char_produces_no_glyph_for_a_nerd_font_icon_in_generic_monospace() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();

        let rasterized = Renderer::rasterize_char(
            NERD_FONT_GEAR_ICON,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            f32::MAX,
            f32::MAX,
        );

        assert!(rasterized.is_none());
    }

    #[test]
    fn rasterize_char_re_rasterizes_smaller_when_the_natural_glyph_overflows_the_cell() {
        let mut font_system = glyphon::FontSystem::new();
        let large_metrics = glyphon::Metrics::new(64.0, 70.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();

        let unconstrained = Renderer::rasterize_char(
            'A',
            &mut font_system,
            &mut swash_cache,
            large_metrics,
            &attrs,
            f32::MAX,
            f32::MAX,
        )
        .expect("a basic ASCII letter should always rasterize in a generic monospace font");
        assert!(unconstrained.width as f32 > 8.0 || unconstrained.height as f32 > 8.0);

        let constrained = Renderer::rasterize_char(
            'A',
            &mut font_system,
            &mut swash_cache,
            large_metrics,
            &attrs,
            8.0,
            8.0,
        )
        .expect("shrinking the font size should still produce a glyph");

        assert!(
            constrained.width as f32 <= 8.0 + 1.0,
            "glyph width {} did not shrink to fit an 8px cell",
            constrained.width
        );
        assert!(
            constrained.height as f32 <= 8.0 + 1.0,
            "glyph height {} did not shrink to fit an 8px cell",
            constrained.height
        );
        assert_eq!(constrained.data.len(), constrained.width as usize * constrained.height as usize);
    }

    #[test]
    fn glyph_id_for_char_falls_back_to_a_nerd_font_for_a_private_use_area_icon() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            NERD_FONT_GEAR_ICON,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        let id = id.expect("a nerd-font fallback should resolve a real glyph for this icon");
        let entry = glyph_cache.entries[id as usize]
            .as_ref()
            .expect("a resolved glyph id must have a cached entry");
        assert!(entry.width > 0);
        assert!(entry.height > 0);
    }

    #[test]
    fn glyph_id_for_char_caches_a_nerd_font_fallback_lookup_so_it_is_not_repeated() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let first = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            NERD_FONT_GEAR_ICON,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );
        assert!(first.is_some());
        let families_after_first_lookup = glyph_cache
            .fallback_families_by_char
            .get(&NERD_FONT_GEAR_ICON)
            .cloned();
        assert!(families_after_first_lookup.is_some());

        let second = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            NERD_FONT_GEAR_ICON,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        assert_eq!(first, second);
        assert_eq!(glyph_cache.entries.len(), 1);
        assert_eq!(
            glyph_cache.fallback_families_by_char.get(&NERD_FONT_GEAR_ICON).cloned(),
            families_after_first_lookup
        );
    }

    #[test]
    fn glyph_id_for_char_degrades_gracefully_with_no_fallback_font_installed() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();
        glyph_cache
            .fallback_families_by_char
            .insert(NERD_FONT_GEAR_ICON, Vec::new());

        let id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            NERD_FONT_GEAR_ICON,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        assert_eq!(id, None);
    }

    #[test]
    fn glyph_id_for_char_still_resolves_the_nerd_font_fallback_at_a_non_default_weight() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let bold_attrs = attrs.clone().weight(glyphon::Weight::BOLD);
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            NERD_FONT_GEAR_ICON,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &bold_attrs,
                    f32::MAX,
            f32::MAX,
        );

        let id = id.expect(
            "a nerd-font fallback search carrying a bold weight should still resolve a real glyph",
        );
        let entry = glyph_cache.entries[id as usize]
            .as_ref()
            .expect("a resolved glyph id must have a cached entry");
        assert!(entry.width > 0);
        assert!(entry.height > 0);
    }

    const CJK_CHARACTER: char = '\u{4f60}';
    const EMOJI_CHARACTER: char = '\u{1f680}';

    #[test]
    fn glyph_id_for_char_falls_back_to_a_cjk_font_for_a_cjk_character() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            CJK_CHARACTER,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        let id = id.expect("a charset-based fallback should resolve a real glyph for this CJK character");
        let entry = glyph_cache.entries[id as usize]
            .as_ref()
            .expect("a resolved glyph id must have a cached entry");
        assert!(entry.width > 0);
        assert!(entry.height > 0);
    }

    #[test]
    fn glyph_id_for_char_falls_back_to_an_emoji_font_for_an_emoji_character() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            EMOJI_CHARACTER,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        let id = id.expect("a charset-based fallback should resolve a real glyph for this emoji");
        let entry = glyph_cache.entries[id as usize]
            .as_ref()
            .expect("a resolved glyph id must have a cached entry");
        assert!(entry.width > 0);
        assert!(entry.height > 0);
    }

    #[test]
    fn glyph_id_for_char_degrades_gracefully_with_no_cjk_font_installed() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();
        glyph_cache
            .fallback_families_by_char
            .insert(CJK_CHARACTER, Vec::new());

        let id = Renderer::glyph_id_for_char(
            &mut glyph_cache,
            CJK_CHARACTER,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
                    f32::MAX,
            f32::MAX,
        );

        assert_eq!(id, None);
    }

    #[test]
    fn find_fallback_families_for_char_is_specific_to_the_requested_character() {
        let font_system = glyphon::FontSystem::new();

        let cjk_families =
            Renderer::find_fallback_families_for_char(font_system.db(), CJK_CHARACTER);
        let emoji_families =
            Renderer::find_fallback_families_for_char(font_system.db(), EMOJI_CHARACTER);

        assert!(!cjk_families.is_empty());
        assert!(!emoji_families.is_empty());
        assert_ne!(cjk_families, emoji_families);
    }

    #[test]
    fn measure_cell_size_scales_proportionally_with_scale_factor() {
        let (base_width, base_height) = Renderer::measure_cell_size("monospace", 13.0);
        let scaled_font_size = Renderer::physical_font_size(13.0, 2.0);
        let (scaled_width, scaled_height) = Renderer::measure_cell_size("monospace", scaled_font_size);

        assert!((scaled_width - base_width * 2.0).abs() < 0.5);
        assert!((scaled_height - base_height * 2.0).abs() < 0.5);
    }

    #[test]
    fn rects_intersect_detects_overlap_and_touching_edges_as_not_overlapping() {
        assert!(Renderer::rects_intersect((0.0, 0.0, 10.0, 10.0), (5.0, 5.0, 10.0, 10.0)));
        assert!(!Renderer::rects_intersect((0.0, 0.0, 10.0, 10.0), (10.0, 0.0, 10.0, 10.0)));
        assert!(!Renderer::rects_intersect((0.0, 0.0, 10.0, 10.0), (0.0, 10.0, 10.0, 10.0)));
    }

    #[test]
    fn menu_pixel_rect_is_none_for_a_zero_size_or_empty_menu() {
        let items = ["Copy"];
        assert!(Renderer::menu_pixel_rect(&ContextMenuView {
            x: 10.0,
            y: 10.0,
            width: 0.0,
            item_height: 20.0,
            items: &items,
            highlighted: None,
            separator_before: None,
        })
        .is_none());
        assert!(Renderer::menu_pixel_rect(&ContextMenuView {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            item_height: 0.0,
            items: &items,
            highlighted: None,
            separator_before: None,
        })
        .is_none());
        let no_items: [&str; 0] = [];
        assert!(Renderer::menu_pixel_rect(&ContextMenuView {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            item_height: 20.0,
            items: &no_items,
            highlighted: None,
            separator_before: None,
        })
        .is_none());
    }

    fn sample_context_menu_render_args(
        items: &[&str],
        highlighted: Option<usize>,
        separator_before: Option<usize>,
    ) -> (Vec<QuadInstance>, Vec<glyphon::CustomGlyph>) {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let menu = ContextMenuView {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            item_height: 20.0,
            items,
            highlighted,
            separator_before,
        };

        Renderer::build_context_menu_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            16.0,
            13.0,
            false,
            800.0,
            600.0,
            monkeycode_vt::Rgb { r: 0, g: 0, b: 0 },
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            monkeycode_vt::Rgb { r: 128, g: 128, b: 128 },
            &menu,
        )
    }

    #[test]
    fn context_menu_render_always_draws_a_border_and_a_fill_quad() {
        let items = ["Copy", "Paste"];
        let (bg, _) = sample_context_menu_render_args(&items, None, None);
        assert_eq!(bg.len(), 2);
    }

    #[test]
    fn context_menu_render_adds_one_quad_for_the_highlighted_row() {
        let items = ["Copy", "Paste"];
        let (bg, _) = sample_context_menu_render_args(&items, Some(0), None);
        assert_eq!(bg.len(), 3);
    }

    #[test]
    fn context_menu_render_derives_its_colors_from_the_theme_not_fixed_constants() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let items = ["Copy", "Paste"];
        let menu = ContextMenuView {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            item_height: 20.0,
            items: &items,
            highlighted: Some(0),
            separator_before: None,
        };

        let default_bg = monkeycode_vt::Rgb { r: 10, g: 20, b: 30 };
        let accent = monkeycode_vt::Rgb { r: 0, g: 0, b: 255 };

        let (bg, _) = Renderer::build_context_menu_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            16.0,
            13.0,
            false,
            800.0,
            600.0,
            default_bg,
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            accent,
            &menu,
        );

        let menu_fill_color = bg[1].color;
        let highlight_color = bg[2].color;
        assert!(menu_fill_color[2] < 0.3, "menu fill should stay near the dark bg: {menu_fill_color:?}");
        assert!(
            highlight_color[2] > menu_fill_color[2] + 0.1,
            "highlighted row should visibly blend the accent color in: {highlight_color:?} vs {menu_fill_color:?}"
        );
    }

    #[test]
    fn context_menu_render_adds_one_quad_for_the_separator() {
        let items = ["Copy", "Paste", "Split Horizontal"];
        let (bg, _) = sample_context_menu_render_args(&items, None, Some(2));
        assert_eq!(bg.len(), 3);
    }

    #[test]
    fn context_menu_render_ignores_a_separator_before_the_first_item() {
        let items = ["Copy", "Paste"];
        let (bg, _) = sample_context_menu_render_args(&items, None, Some(0));
        assert_eq!(bg.len(), 2);
    }

    #[test]
    fn render_excludes_only_the_glyphs_whose_cell_falls_under_an_open_context_menu() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells: Vec<monkeycode_vt::Cell> = "ABCD"
            .chars()
            .map(|c| monkeycode_vt::Cell {
                c,
                bg: default_bg,
                ..monkeycode_vt::Cell::default()
            })
            .collect();
        let cell_width = 20.0;
        let cell_height = 30.0;

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            4,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );

        assert_eq!(row.glyphs.len(), 4);

        let covered_left = &row.glyphs[1];
        let covered_right = &row.glyphs[2];
        let menu_x = covered_left.left;
        let menu_width = (covered_right.left + covered_right.width) - menu_x;
        let items = ["item"];
        let menu = ContextMenuView {
            x: menu_x,
            y: 0.0,
            width: menu_width,
            item_height: cell_height,
            items: &items,
            highlighted: None,
            separator_before: None,
        };
        let menu_rect = Renderer::menu_pixel_rect(&menu).expect("menu rect should be computed");

        let row_cache = [row.clone()];
        let filtered = Renderer::collect_frame_glyphs(row_cache.iter(), &[menu_rect]);

        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].id, row.glyphs[0].id);
        assert_eq!(filtered[0].left, row.glyphs[0].left);
        assert_eq!(filtered[1].id, row.glyphs[3].id);
        assert_eq!(filtered[1].left, row.glyphs[3].left);

        let unfiltered = Renderer::collect_frame_glyphs(row_cache.iter(), &[]);
        assert_eq!(unfiltered.len(), 4);
    }

    #[test]
    fn opacity_crosses_alpha_threshold_detects_opaque_to_transparent() {
        assert!(Renderer::opacity_crosses_alpha_threshold(true, 0.7));
    }

    #[test]
    fn opacity_crosses_alpha_threshold_detects_transparent_to_opaque() {
        assert!(Renderer::opacity_crosses_alpha_threshold(false, 1.0));
    }

    #[test]
    fn opacity_crosses_alpha_threshold_is_false_within_the_same_regime() {
        assert!(!Renderer::opacity_crosses_alpha_threshold(true, 1.0));
        assert!(!Renderer::opacity_crosses_alpha_threshold(false, 0.3));
        assert!(!Renderer::opacity_crosses_alpha_threshold(false, 0.9));
    }

    #[test]
    fn collect_frame_glyphs_excludes_glyphs_covered_by_either_of_two_overlay_rects() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells: Vec<monkeycode_vt::Cell> = "ABCD"
            .chars()
            .map(|c| monkeycode_vt::Cell {
                c,
                bg: default_bg,
                ..monkeycode_vt::Cell::default()
            })
            .collect();

        let row = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            4,
            20.0,
            30.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
            None,
            0.0,
            0.0,
        );
        assert_eq!(row.glyphs.len(), 4);

        let rect_a = Renderer::glyph_pixel_rect(&row.glyphs[0]);
        let rect_b = Renderer::glyph_pixel_rect(&row.glyphs[2]);
        let row_cache = [row.clone()];

        let filtered = Renderer::collect_frame_glyphs(row_cache.iter(), &[rect_a, rect_b]);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].id, row.glyphs[1].id);
        assert_eq!(filtered[1].id, row.glyphs[3].id);
    }

    #[test]
    fn build_row_positions_cells_relative_to_a_panel_origin() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cell = monkeycode_vt::Cell {
            c: 'A',
            bg: monkeycode_vt::Rgb { r: 10, g: 20, b: 30 },
            ..monkeycode_vt::Cell::default()
        };
        let cells = vec![cell];
        let (cell_width, cell_height) = (10.0, 20.0);
        let (surface_width, surface_height) = (800.0, 400.0);
        let (origin_x, origin_y) = (400.0, 100.0);

        let at_origin_zero = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            0.0,
            0.0,
        );
        let at_panel_origin = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells,
            0,
            1,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            origin_x,
            origin_y,
        );

        let expected_bg = Renderer::pixel_rect_to_ndc(
            origin_x,
            origin_y,
            cell_width,
            cell_height,
            surface_width,
            surface_height,
        );
        assert_eq!(at_panel_origin.bg.len(), 1);
        assert_eq!(at_panel_origin.bg[0].ndc_offset, expected_bg.0);

        assert_eq!(at_panel_origin.glyphs[0].left - at_origin_zero.glyphs[0].left, origin_x);
        assert_eq!(at_panel_origin.glyphs[0].top - at_origin_zero.glyphs[0].top, origin_y);
    }

    #[test]
    fn two_panels_with_distinct_origins_and_grids_do_not_interfere() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells_a: Vec<monkeycode_vt::Cell> = "AB"
            .chars()
            .map(|c| monkeycode_vt::Cell { c, bg: default_bg, ..monkeycode_vt::Cell::default() })
            .collect();
        let cells_b: Vec<monkeycode_vt::Cell> = "XYZ"
            .chars()
            .map(|c| monkeycode_vt::Cell { c, bg: default_bg, ..monkeycode_vt::Cell::default() })
            .collect();
        let (cell_width, cell_height) = (10.0, 20.0);
        let (surface_width, surface_height) = (800.0, 400.0);

        let row_a = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells_a,
            0,
            2,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            0.0,
            0.0,
        );
        let row_b = Renderer::build_row(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            &cells_b,
            0,
            3,
            cell_width,
            cell_height,
            16.0,
            default_bg,
            1.0,
            false,
            surface_width,
            surface_height,
            None,
            400.0,
            0.0,
        );

        assert_eq!(row_a.glyphs.len(), 2);
        assert_eq!(row_b.glyphs.len(), 3);
        assert!(row_a.glyphs.iter().all(|g| g.left < 400.0));
        assert!(row_b.glyphs.iter().all(|g| g.left >= 400.0));
    }

    #[test]
    fn render_panel_into_cache_rebuilds_when_a_different_pane_reuses_the_same_rect_and_grid() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();
        let mut cache = PanelCache::default();

        let default_bg = monkeycode_vt::Rgb { r: 0, g: 0, b: 0 };
        let cells_a: Vec<monkeycode_vt::Cell> = "AB"
            .chars()
            .map(|c| monkeycode_vt::Cell { c, bg: default_bg, ..monkeycode_vt::Cell::default() })
            .collect();
        let cells_x: Vec<monkeycode_vt::Cell> = "XY"
            .chars()
            .map(|c| monkeycode_vt::Cell { c, bg: default_bg, ..monkeycode_vt::Cell::default() })
            .collect();

        let panel_a = PanelView {
            pane_id: 1,
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
            cells: &cells_a,
            rows: 1,
            cols: 2,
            cursor: None,
            damage: monkeycode_vt::Damage::Full,
            bell_flash: false,
            external_input_flash: false,
            focused: true,
            agent_status: None,
        };
        Renderer::render_panel_into_cache(
            &panel_a,
            &mut cache,
            false,
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
        );
        let glyph_id_for_a = cache.rows[0].glyphs[0].id;

        // Same rect, same grid, no reported damage: this is exactly the
        // scenario a tab switch between two same-size single-pane tabs
        // produces. Only `pane_id` differs.
        let panel_x = PanelView {
            pane_id: 2,
            cells: &cells_x,
            damage: monkeycode_vt::Damage::Partial(Vec::new()),
            ..panel_a
        };
        Renderer::render_panel_into_cache(
            &panel_x,
            &mut cache,
            false,
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            default_bg,
            1.0,
            false,
            800.0,
            400.0,
        );

        assert_eq!(cache.pane_id, Some(2));
        let glyph_id_for_x = cache.rows[0].glyphs[0].id;
        assert_ne!(
            glyph_id_for_a, glyph_id_for_x,
            "switching to a different pane at the same rect/grid must rebuild the row instead \
             of keeping the previous pane's cached glyphs"
        );
    }

    #[test]
    fn compute_dividers_is_empty_for_a_single_panel_filling_the_surface() {
        let panels = [(0.0, 0.0, 100.0, 100.0)];
        assert!(compute_dividers(&panels, 100.0, 100.0).is_empty());
    }

    #[test]
    fn compute_dividers_emits_one_vertical_divider_for_a_simple_vertical_split() {
        let panels = [(0.0, 0.0, 50.0, 100.0), (50.0, 0.0, 50.0, 100.0)];
        let dividers = compute_dividers(&panels, 100.0, 100.0);
        assert_eq!(dividers.len(), 1);
        assert_eq!(dividers[0].1, 0.0);
        assert_eq!(dividers[0].3, 100.0);
    }

    #[test]
    fn compute_dividers_emits_one_horizontal_divider_for_a_simple_horizontal_split() {
        let panels = [(0.0, 0.0, 100.0, 50.0), (0.0, 50.0, 100.0, 50.0)];
        let dividers = compute_dividers(&panels, 100.0, 100.0);
        assert_eq!(dividers.len(), 1);
        assert_eq!(dividers[0].0, 0.0);
        assert_eq!(dividers[0].2, 100.0);
    }

    #[test]
    fn compute_dividers_emits_four_segments_for_a_two_by_two_grid() {
        let panels = [
            (0.0, 0.0, 50.0, 50.0),
            (50.0, 0.0, 50.0, 50.0),
            (0.0, 50.0, 50.0, 50.0),
            (50.0, 50.0, 50.0, 50.0),
        ];
        let dividers = compute_dividers(&panels, 100.0, 100.0);
        assert_eq!(dividers.len(), 4);
    }

    #[test]
    fn external_input_flash_color_is_distinct_from_agent_status_colors() {
        assert_ne!(EXTERNAL_INPUT_FLASH_COLOR, AGENT_STATUS_IDLE_COLOR);
        assert_ne!(EXTERNAL_INPUT_FLASH_COLOR, AGENT_STATUS_WORKING_COLOR);
        assert_ne!(EXTERNAL_INPUT_FLASH_COLOR, AGENT_STATUS_DONE_COLOR);
        assert_ne!(EXTERNAL_INPUT_FLASH_COLOR, AGENT_STATUS_BLOCKED_COLOR);
        assert_ne!(EXTERNAL_INPUT_FLASH_COLOR, AGENT_STATUS_ERROR_COLOR);
    }

    #[test]
    fn compute_focus_border_quads_covers_all_four_edges_of_the_panel() {
        let quads = compute_focus_border_quads(10.0, 20.0, 100.0, 50.0, 2.0);
        assert_eq!(quads[0], (10.0, 20.0, 100.0, 2.0));
        assert_eq!(quads[1], (10.0, 68.0, 100.0, 2.0));
        assert_eq!(quads[2], (10.0, 20.0, 2.0, 50.0));
        assert_eq!(quads[3], (108.0, 20.0, 2.0, 50.0));
    }

    #[test]
    fn compute_focus_border_rects_is_empty_with_a_single_panel_even_when_focused() {
        let panels = [(0.0, 0.0, 100.0, 100.0, true)];
        assert!(compute_focus_border_rects(&panels, 2.0).is_empty());
    }

    #[test]
    fn compute_focus_border_rects_is_empty_when_no_panel_is_focused() {
        let panels = [(0.0, 0.0, 50.0, 100.0, false), (50.0, 0.0, 50.0, 100.0, false)];
        assert!(compute_focus_border_rects(&panels, 2.0).is_empty());
    }

    #[test]
    fn compute_focus_border_rects_draws_only_around_the_focused_panel() {
        let panels = [(0.0, 0.0, 50.0, 100.0, false), (50.0, 0.0, 50.0, 100.0, true)];
        let rects = compute_focus_border_rects(&panels, 2.0);
        assert_eq!(rects.len(), 4);
        for rect in &rects {
            assert!(rect.0 >= 50.0);
        }
    }

    #[test]
    fn distribute_tab_widths_gives_a_single_tab_the_entire_available_width() {
        let widths = distribute_tab_widths(380.0, &[20.0], 10.0);
        assert_eq!(widths, vec![380.0]);
    }

    #[test]
    fn distribute_tab_widths_splits_two_comfortable_labels_evenly() {
        let widths = distribute_tab_widths(200.0, &[100.0, 100.0], 10.0);
        assert_eq!(widths, vec![100.0, 100.0]);
    }

    #[test]
    fn distribute_tab_widths_never_shrinks_a_tab_below_the_minimum() {
        let widths = distribute_tab_widths(120.0, &[500.0, 20.0, 20.0], 30.0);
        assert_eq!(widths.len(), 3);
        for width in &widths {
            assert!(*width >= 30.0);
        }
        assert!((widths.iter().sum::<f32>() - 120.0).abs() < 0.01);
        assert_eq!(widths[1], 30.0);
        assert_eq!(widths[2], 30.0);
    }

    #[test]
    fn distribute_tab_widths_stretches_short_labels_to_fill_all_spare_space() {
        let widths = distribute_tab_widths(2000.0, &[80.0, 80.0], 10.0);
        assert_eq!(widths, vec![1000.0, 1000.0]);
        assert_eq!(widths.iter().sum::<f32>(), 2000.0);
    }

    #[test]
    fn distribute_tab_widths_gives_the_extra_space_only_to_the_shorter_label() {
        let widths = distribute_tab_widths(400.0, &[300.0, 50.0], 10.0);
        assert_eq!(widths[0], 325.0);
        assert_eq!(widths[1], 75.0);
    }

    #[test]
    fn distribute_tab_widths_returns_empty_for_no_tabs() {
        assert!(distribute_tab_widths(400.0, &[], 10.0).is_empty());
    }

    #[test]
    fn build_tab_bar_render_draws_the_strip_the_new_tab_button_and_every_label() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let labels = ["1", "2"];
        let tab_bar = TabBarView {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 20.0,
            new_tab_button_width: 20.0,
            close_button_width: 0.0,
            labels: &labels,
            widths: &[20.0, 20.0],
            active: 1,
        };

        let (bg, glyphs) = Renderer::build_tab_bar_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            false,
            400.0,
            20.0,
            monkeycode_vt::Rgb { r: 0, g: 0, b: 0 },
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            monkeycode_vt::Rgb { r: 128, g: 128, b: 128 },
            &tab_bar,
        );

        // strip background + new-tab-button background + 1 active-tab highlight.
        assert_eq!(bg.len(), 3);
        assert!(!glyphs.is_empty());
    }

    #[test]
    fn build_tab_bar_render_centers_the_label_left_of_the_close_button_glyph() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let labels = ["1"];
        let tab_bar = TabBarView {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 20.0,
            new_tab_button_width: 0.0,
            close_button_width: 18.0,
            labels: &labels,
            widths: &[100.0],
            active: 0,
        };

        let (_, glyphs) = Renderer::build_tab_bar_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            false,
            400.0,
            20.0,
            monkeycode_vt::Rgb { r: 0, g: 0, b: 0 },
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            monkeycode_vt::Rgb { r: 128, g: 128, b: 128 },
            &tab_bar,
        );

        assert_eq!(glyphs.len(), 2, "expected the label glyph and the close-button glyph: {glyphs:?}");
        let label_glyph = glyphs.iter().min_by(|a, b| a.left.partial_cmp(&b.left).unwrap()).unwrap();
        let close_glyph = glyphs.iter().max_by(|a, b| a.left.partial_cmp(&b.left).unwrap()).unwrap();

        // A left-aligned layout would put the label near x=5; centered in the
        // 82px left of the close button, it should sit much further right.
        assert!(label_glyph.left > 20.0, "label should be centered, not left-aligned: {:?}", label_glyph.left);
        // The close button glyph must stay inside its own reserved region on the right.
        assert!(close_glyph.left >= 82.0, "close glyph should be inside the reserved right-hand region: {:?}", close_glyph.left);
    }

    #[test]
    fn build_tab_bar_render_derives_its_colors_from_the_theme_not_fixed_constants() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let labels = ["1", "2"];
        let tab_bar = TabBarView {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 20.0,
            new_tab_button_width: 20.0,
            close_button_width: 0.0,
            labels: &labels,
            widths: &[20.0, 20.0],
            active: 1,
        };

        let default_bg = monkeycode_vt::Rgb { r: 10, g: 20, b: 30 };
        let accent = monkeycode_vt::Rgb { r: 255, g: 0, b: 0 };

        let (bg, _) = Renderer::build_tab_bar_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            false,
            400.0,
            20.0,
            default_bg,
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            accent,
            &tab_bar,
        );

        let strip_color = bg[0].color;
        let active_tab_color = bg[2].color;
        // The strip is a shade of default_bg (near-black), the active tab blends
        // in the accent (red), so it must end up with far more red than the strip.
        assert!(strip_color[0] < 0.1, "strip should stay close to the dark bg: {strip_color:?}");
        assert!(
            active_tab_color[0] > strip_color[0] + 0.1,
            "active tab should visibly blend the accent color in: {active_tab_color:?} vs {strip_color:?}"
        );
    }

    #[test]
    fn build_tab_bar_render_is_empty_for_a_zero_size_bar() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let labels: [&str; 0] = [];
        let tab_bar = TabBarView {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            new_tab_button_width: 0.0,
            close_button_width: 0.0,
            labels: &labels,
            widths: &[],
            active: 0,
        };

        let (bg, glyphs) = Renderer::build_tab_bar_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            false,
            400.0,
            20.0,
            monkeycode_vt::Rgb { r: 0, g: 0, b: 0 },
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            monkeycode_vt::Rgb { r: 128, g: 128, b: 128 },
            &tab_bar,
        );

        assert!(bg.is_empty());
        assert!(glyphs.is_empty());
    }

    #[test]
    fn build_tab_bar_render_clamps_an_overlong_label_to_its_own_tab_rect() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let labels = ["terminal-one", "terminal-two"];
        let tab_bar = TabBarView {
            x: 0.0,
            y: 0.0,
            width: 40.0,
            height: 20.0,
            new_tab_button_width: 0.0,
            close_button_width: 0.0,
            labels: &labels,
            widths: &[20.0, 20.0],
            active: 0,
        };

        let (_, glyphs) = Renderer::build_tab_bar_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            false,
            400.0,
            20.0,
            monkeycode_vt::Rgb { r: 0, g: 0, b: 0 },
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            monkeycode_vt::Rgb { r: 128, g: 128, b: 128 },
            &tab_bar,
        );

        let first_tab_rect = (0.0, 0.0, 20.0, 20.0);
        let second_tab_rect = (20.0, 0.0, 20.0, 20.0);
        for glyph in &glyphs {
            let rect = Renderer::glyph_pixel_rect(glyph);
            assert!(
                Renderer::rect_fully_within(rect, first_tab_rect)
                    || Renderer::rect_fully_within(rect, second_tab_rect),
                "glyph at {rect:?} escaped both tab rects"
            );
        }
    }

    #[test]
    fn build_tab_bar_render_with_many_narrow_tabs_never_overlaps_adjacent_label_glyphs() {
        let mut font_system = glyphon::FontSystem::new();
        let metrics = glyphon::Metrics::new(16.0, 20.0);
        let attrs = glyphon::Attrs::new().family(Renderer::resolve_family("monospace"));
        let mut swash_cache = glyphon::SwashCache::new();
        let mut glyph_cache = GlyphCache::default();

        let tab_count = 15;
        let labels: Vec<String> = (0..tab_count).map(|i| format!("terminal-{i}")).collect();
        let label_refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let min_width = 20.0;
        let widths = vec![min_width; tab_count];

        let tab_bar = TabBarView {
            x: 0.0,
            y: 0.0,
            width: min_width * tab_count as f32,
            height: 20.0,
            new_tab_button_width: 0.0,
            close_button_width: 0.0,
            labels: &label_refs,
            widths: &widths,
            active: 0,
        };

        let (_, glyphs) = Renderer::build_tab_bar_render(
            &mut glyph_cache,
            &mut font_system,
            &mut swash_cache,
            metrics,
            &attrs,
            10.0,
            20.0,
            16.0,
            false,
            400.0,
            20.0,
            monkeycode_vt::Rgb { r: 0, g: 0, b: 0 },
            monkeycode_vt::Rgb { r: 255, g: 255, b: 255 },
            monkeycode_vt::Rgb { r: 128, g: 128, b: 128 },
            &tab_bar,
        );

        for (i, a) in glyphs.iter().enumerate() {
            for b in glyphs.iter().skip(i + 1) {
                assert!(
                    !Renderer::rects_intersect(Renderer::glyph_pixel_rect(a), Renderer::glyph_pixel_rect(b)),
                    "glyphs {:?} and {:?} overlap",
                    Renderer::glyph_pixel_rect(a),
                    Renderer::glyph_pixel_rect(b)
                );
            }
        }
    }
}
