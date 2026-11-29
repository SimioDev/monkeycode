use super::*;

impl<'window> Renderer<'window> {
    pub(crate) fn build_quad_pipeline(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        premultiplied_alpha: bool,
    ) -> wgpu::RenderPipeline {
        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("monkeyshell_renderer quad shader"),
            source: wgpu::ShaderSource::Wgsl(QUAD_SHADER_SRC.into()),
        });

        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("monkeyshell_renderer quad pipeline"),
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

    pub(crate) fn reconfigure_alpha_mode(&mut self, new_opacity: f32) {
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

    pub(crate) fn should_skip_resize(current: (u32, u32), requested: (u32, u32)) -> bool {
        current == requested
    }

    pub(crate) fn reconfigure(&mut self) {
        self.surface.configure(&self.device, &self.surface_config);
    }
}
